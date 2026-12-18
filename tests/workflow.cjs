// Offline integration tests for 0.8. Only a temporary Git project and loopback
// model fixtures are used. Pass the native executable as argv[2] on Linux.
const fs=require('node:fs'),os=require('node:os'),path=require('node:path');
const {spawn,execFileSync}=require('node:child_process');
const {randomUUID}=require('node:crypto');
const http=require('node:http'), assert=require('node:assert/strict');
const repo=path.resolve(__dirname,'..'), exe=path.resolve(process.argv[2]||path.join(repo,'runtime','win-x64','evoagent.exe'));
const delay=ms=>new Promise(r=>setTimeout(r,ms));
const base='http://127.0.0.1:47832/api/';
async function api(route,body){
  const r=await fetch(base+route,{headers:{'X-Evo-Request':'1','Content-Type':'application/json'},method:body?'POST':'GET',body:body?JSON.stringify(body):undefined});
  if(!r.ok)throw Error(route+' '+await r.text());
  return r.status===204?null:r.json();
}
async function until(check,msg,ms=15000) {
  const limit=Date.now()+ms;
  do{const x=await check();if(x)return x; await delay(60);}while(Date.now()<limit);
  throw Error(msg);
}
async function main(){
  const tmp=fs.mkdtempSync(path.join(os.tmpdir(),'Evo-08-'));
  const root=path.join(tmp,'中文 项目'),data=path.join(tmp,'data'),cfg=path.join(tmp,'config.json');
  fs.mkdirSync(root);fs.mkdirSync(data);
  const git=(...a)=>execFileSync('git',a,{cwd:root,stdio:'pipe'});
  git('init','-q');fs.writeFileSync(path.join(root,'sample.txt'),'base');git('add','sample.txt');
  git('-c','user.email=test@example.invalid','-c','user.name=fixture','commit','-qm','seed');
  const legacy=path.join(data,'shared-room.json');
  fs.writeFileSync(legacy,JSON.stringify({root,minutes:7,enabled:false,serial:1,items:[
    {id:1,author:'旧会话',audience:null,time:1,kind:'user',text:'保留记录',job:0}],queue:[],requests:['old']}));
  const calls=[],holds=new Map(),unexpected=[];
  const mock=http.createServer(async(req,res)=>{
    try{
      let raw='';for await(const chunk of req)raw+=chunk;
      const q=JSON.parse(raw),m=q.model,t=q.messages.find(x=>x.role==='user').content;
      const marker=t.split('\n').at(-1), key=marker+'-'+m;
      const respond=content=>{res.setHeader('Content-Type','application/json');res.end(JSON.stringify({model:m,choices:[{message:{content}}],usage:{prompt_tokens:3,completion_tokens:2,cost_usd:0.01}}));};
      calls.push({key,m,t,q});
      if(marker.startsWith('HOLD-')){holds.set(key,()=>{holds.delete(key);respond('answer-'+key)});return;}
      const tool=q.messages[0].content.includes('"action":"write"');
      if(tool){
        const round=(q.messages.length-2)/2;
        const action=[
          {action:'list',path:''},{action:'read',path:'sample.txt'},
          {action:'write',path:'../escape.txt',content:'not allowed'},
          {action:'write',path:'src/'+m+'.txt',content:'changed '+m},
          {action:'finish',answer:'修改完成'}
        ][round];
        if(round===2)assert.match(q.messages.at(-1).content,/base/);
        if(round===3)assert.equal(JSON.parse(q.messages.at(-1).content).ok,false);
        if(round===4)assert.equal(JSON.parse(q.messages.at(-1).content).ok,true);
        respond(JSON.stringify(action));return;
      }
      if(t.includes('COORDINATE-08')&&q.messages[0].content.includes('本次可派单')){
        respond(JSON.stringify({reply:'分配',assignments:['@B 任务 B','@A 任务 A']}));return;
      }
      respond('普通回答 '+m);
    }catch(e){unexpected.push(e.message);res.writeHead(500);res.end('{}');}
  });
  await new Promise(r=>mock.listen(0,'127.0.0.1',r));
  const url='http://127.0.0.1:'+mock.address().port+'/v1';
  const template=JSON.parse(fs.readFileSync(path.join(repo,'config.example.json')));
  Object.assign(template,{project_name:'08-'+path.basename(tmp),project_root:root,api_endpoint:url,api_model:'fixture',api_key_env:'',max_parallel_tasks:4,task_timeout_secs:40});
  fs.writeFileSync(cfg,JSON.stringify(template));
  let proc;
  async function start(){
    proc=spawn(exe,['--launch'],{cwd:repo,stdio:'inherit',env:{...process.env,EVO_CONFIG:cfg,EVO_DATA_DIR:data,CODEX_HOME:path.join(tmp,'none'),EVO_START_BROWSER:''}});
    await until(async()=>{if(proc.exitCode!==null)throw Error('启动失败');try{return (await api('state')).project===template.project_name;}catch{return false}},'启动超时');
  }
  async function stop(){if(proc && proc.exitCode===null&&!proc.signalCode){const ended=new Promise(r=>proc.once('exit',r));proc.kill();await ended;}}
  const member=(id,name,stage,position)=>api('member',{id,name,stage,position,engine:'Api',profile:{endpoint:url,model:name,protocol:'chat'}});
  const policy={mode:'discussion',schedule:'staged',permission:'ask',curlWrite:false,curlRead:false,followups:false,network:true};
  const settings=over=>api('room/settings',{requestId:randomUUID(),policy:Object.assign(policy,over)});
  const send=(text,p={})=>api('room/message',{requestId:randomUUID(),target:'*',text,...p});
  const drain=()=>until(async()=>{const r=await api('room');return !r.pending.length&&r;},'队列未完成');
  const gate=async n=>until(()=>holds.size===n,'实际并发不符，期望 '+n+'，当前 '+[...holds.keys()]);
  const release=key=>{assert(holds.has(key),key);holds.get(key)();};
  const releaseAll=()=>[...holds.values()].forEach(f=>f());
  const jobs=async()=> (await api('state')).state.jobs;
  try{
    await start();
    assert.equal((await api('state')).version,JSON.parse(require('node:fs').readFileSync(require('node:path').join(__dirname,'..','Cargo.toml'),'utf8').match(/^version\s*=\s*("[^"]+")/m)[1]));
    assert.equal((await api('room')).items[0].text,'保留记录');
    assert.equal((await api('room')).minutes,7);
    await member('lead-1','L',10,'ROLE-LEAD');await member('worker-1','A',2,'ROLE-WRITER');await member('worker-2','B',2,'ROLE-REVIEW');
    const id=randomUUID();
    await Promise.all([send('HOLD-1',{requestId:id}),send('HOLD-1',{requestId:id})]);
    await gate(2);
    assert.deepEqual([...holds.keys()].sort(),['HOLD-1-A','HOLD-1-B']);
    assert.equal((await api('room')).pending.filter(x=>x.status==='running').length,2);
    release('HOLD-1-A');await delay(450);
    assert(!holds.has('HOLD-1-L'),'后序成员提前执行');
    release('HOLD-1-B');await until(()=>holds.has('HOLD-1-L'),'统筹未按数字执行');
    const lead=calls.at(-1);assert.match(lead.t,/answer-HOLD-1-A/);assert.match(lead.t,/answer-HOLD-1-B/);
    assert(!calls.some(x=>/ROLE-|assignments|项目文件列表|只读任务|Git 状态/.test(JSON.stringify(x.q))));
    releaseAll();const history=await drain();assert.equal(history.items.filter(x=>x.round===id).length,4);
    await send('HOLD-2',{schedule:'parallel'});await gate(3);releaseAll();await drain();
    await send('HOLD-3',{schedule:'serial'});
    for(const m of ['A','B','L']){await gate(1);await delay(300);assert.equal(holds.size,1);release('HOLD-3-'+m);}
    await drain();console.log('PASS · 2/2/10 数字分组、全员并行、逐个执行、无职位讨论和重复请求去重');
    await settings({permission:'read',curlWrite:true});
    await assert.rejects(send('bad',{mode:'task',edit:true}),/禁止/);
    await assert.rejects(api('messages',{message:'@A bad',edit:true}),/禁止/);
    await assert.rejects(send('bad',{edit:true}),/讨论/);
    await settings({permission:'ask',curlWrite:false});
    await send('只返回文本',{mode:'task',edit:true,target:'worker-1'});await drain();
    assert.equal((await jobs()).at(-1).workspace,null);
    await settings({permission:'worktree',curlWrite:true});
    await send('写测试文件',{mode:'task',schedule:'parallel'});await drain();
    const edits=(await jobs()).slice(-3);
    assert.equal(new Set(edits.map(j=>j.workspace)).size,3,JSON.stringify(edits.map(j=>j.error)));
    for(const j of edits){
      assert.equal(j.status,'done',j.error);assert.equal(j.extra_calls,4);assert.equal(j.usage.input,15);
      assert.match(j.output,/已写入/);assert.match(j.changes,/src/);
      assert.equal(fs.readFileSync(path.join(j.workspace,'src',j.addressed_as+'.txt'),'utf8'),'changed '+j.addressed_as);
      assert(!fs.existsSync(path.join(j.workspace,'../escape.txt')));
    }
    assert(!fs.existsSync(path.join(root,'src')));assert.deepEqual(unexpected,[]);
    await api('control',{action:'pause'});
    await send('撤销待执行权限',{mode:'task',target:'lead-1',edit:true});
    await settings({permission:'read'});
    await api('control',{action:'resume'});await drain();
    assert.match((await jobs()).at(-1).error,/撤销/);
    await settings({permission:'ask'});
    const plan=await api('messages',{message:'@L COORDINATE-08',edit:true});
    const children=await until(async()=>{const c=(await jobs()).filter(j=>j.parent===plan.id);return c.length===3&&c.every(j=>j.ended)&&c;},'统筹派单失败');
    assert(children.every(j=>j.status==='done'),JSON.stringify(children.map(j=>j.error)));
    const workers=children.filter(j=>j.role==='worker');assert.equal(new Set(workers.map(j=>j.workspace)).size,2);
    console.log('PASS · 只读拦截、排队撤权、curl 连续五轮读写、工作树隔离、统筹批量派单');
    const before=await api('room');await stop();await start();const after=await api('room');
    assert.deepEqual(after.items,before.items);assert.deepEqual(after.policy,policy);assert(fs.existsSync(legacy));
    assert.equal(after.items.filter(x=>x.text==='保留记录').length,1);
    const {project_root,moltbook,api_endpoint,api_model,api_key_env,...global}=template;
    global.max_calls_per_day=(await api('state')).state.daily+1;
    await api('settings',global);
    await send('预算测试',{mode:'task',target:'worker-2',edit:true});await drain();
    const last=(await jobs()).at(-1);assert.equal(last.status,'failed');assert.match(last.error,/上限/);assert.equal(last.usage.input,3);
    assert.equal((await api('state')).state.mode,'paused');assert.deepEqual(unexpected,[]);
    console.log('PASS · 旧历史单次迁移、重启持久化、工具调用预算限制');
  }finally{
    releaseAll();await stop();await new Promise(r=>mock.close(r));fs.rmSync(tmp,{force:true,recursive:true,maxRetries:4});
  }
}
main().catch(e=>{console.error(e);process.exitCode=1});
