// Offline integration tests for 0.9. Only a temporary Git project and loopback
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
  const tmp=fs.mkdtempSync(path.join(os.tmpdir(),'Evo-09-'));
  const root=path.join(tmp,'中文 项目'),data=path.join(tmp,'data'),cfg=path.join(tmp,'config.json');
  fs.mkdirSync(root);fs.mkdirSync(data);
  const git=(...a)=>execFileSync('git',a,{cwd:root,stdio:'pipe'});
  git('init','-q');fs.writeFileSync(path.join(root,'sample.txt'),'base');git('add','sample.txt');
  git('-c','user.email=test@example.invalid','-c','user.name=fixture','commit','-qm','seed');
  const legacy=path.join(data,'shared-room.json');
  fs.writeFileSync(legacy,JSON.stringify({root,minutes:7,enabled:false,serial:1,items:[
    {id:1,author:'旧会话',audience:null,time:1,kind:'user',text:'保留记录',job:0}],queue:[],requests:['old']}));
  const calls=[],unexpected=[];
  const mock=http.createServer(async(req,res)=>{
    try{
      let raw='';for await(const chunk of req)raw+=chunk;
      const q=JSON.parse(raw),m=q.model,t=q.messages.find(x=>x.role==='user').content;
      const marker=t.split('\n').at(-1), key=marker+'-'+m;
      const respond=content=>{res.setHeader('Content-Type','application/json');res.end(JSON.stringify({model:m,choices:[{message:{content}}],usage:{prompt_tokens:3,completion_tokens:2,cost_usd:0.01}}));};
      calls.push({key,m,t,q});

      if(t.includes('READ-CHECK')){
        const i=(q.messages.length-2)/2;
        assert(!q.messages[0].content.includes('"action":"write"'));
        if(i===1)assert.match(q.messages.at(-1).content,/base/);
        if(i===2)assert.equal(JSON.parse(q.messages.at(-1).content).ok,false);
        respond(JSON.stringify([{action:'read',path:'sample.txt'},{action:'write',path:'sample.txt',content:'blocked'},{action:'finish',answer:'checked'}][i]));
        return;
      }
      respond('result-'+m+'-'+calls.length);
    }catch(e){unexpected.push(e.message);res.writeHead(500);res.end('{}');}
  });
  await new Promise(r=>mock.listen(0,'127.0.0.1',r));
  const url='http://127.0.0.1:'+mock.address().port+'/v1';
  const template=JSON.parse(fs.readFileSync(path.join(repo,'config.example.json')));
  Object.assign(template,{project_name:'09-'+path.basename(tmp),project_root:root,api_endpoint:url,api_model:'fixture',api_key_env:'',max_parallel_tasks:4,task_timeout_secs:40});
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
  const jobs=async()=> (await api('state')).state.jobs;
  try{
    await start();
    assert.equal((await api('state')).version,JSON.parse(require('node:fs').readFileSync(require('node:path').join(__dirname,'..','Cargo.toml'),'utf8').match(/^version\s*=\s*("[^"]+")/m)[1]));
    assert.equal((await api('room')).items[0].text,'保留记录');
    assert.equal((await api('room')).minutes,7);
    await member('lead-1','L',10,'ROLE-LEAD');await member('worker-1','A',2,'ROLE-WRITER');await member('worker-2','B',2,'ROLE-REVIEW');

    const command=(op,v)=>api('room/'+op,{requestId:randomUUID(),...v});
    const stages=[{id:'lead-1',stage:1},{id:'worker-1',stage:1},{id:'worker-2',stage:2}];
    await assert.rejects(command('order',{stages:stages.slice(1)}));
    await command('order',{stages});
    await assert.rejects(send('invalid',{members:['worker-1','worker-1']}));
    await settings({network:false});
    await assert.rejects(send('查询 Moltbook'),/联网/);
    await assert.rejects(send('bad',{readFiles:true,mode:'task'}),/只读工具/);
    await assert.rejects(send('bad',{passes:3,mode:'task'}));
    await settings({network:true,curlRead:true,permission:'read'});
    await send('READ-CHECK',{readFiles:true,mode:'task',target:'worker-1'});await drain();
    const checked=(await jobs()).at(-1);
    assert.equal(checked.status,'done',checked.error);
    assert.equal(checked.extra_calls,2);
    assert.match(checked.output,/checked/);
    assert.equal(fs.readFileSync(path.join(root,'sample.txt'),'utf8'),'base');
    const id=randomUUID(),count=calls.length;
    await send('talk',{requestId:id,passes:2,members:['lead-1','worker-2']});
    const conversation=await drain();
    assert.equal(conversation.items.filter(x=>x.round===id&&x.kind==='reply').length,4);
    assert.deepEqual(calls.slice(count).map(c=>c.m),['L','B','L','B']);
    assert.match(calls[count+2].t,/result-B-/);
    await command('hide',{through:conversation.lastId});
    assert.equal((await api('room')).total,0);
    assert.deepEqual((await api('room?hidden=true')).items,conversation.items);
    console.log('PASS · 节点选择与跨轮顺序、只读工具拦截写入、联网权限、隐藏保留');
    const cancel=randomUUID(),keep=randomUUID();
    await send('1分钟后发总结',{requestId:cancel,target:'worker-1'});
    await send('另一批，一分钟后发总结',{requestId:keep,target:'worker-2'});
    const pending=await until(async()=>{const r=await api('room');return r.pending.filter(v=>v.status==='waiting').length===2&&r;},'等待定时发送失败');
    assert(!pending.items.some(x=>x.kind==='reply'));
    assert((await jobs()).filter(j=>j.delivery?.round===keep).every(j=>!j.output));
    await command('cancel',{round:cancel});
    const n=calls.length;
    await send('timer free',{target:'worker-2'});
    await until(async()=>(await api('room')).items.some(i=>i.kind==='reply'),'定时消息占用成员');
    assert.equal(calls.length,n+1);
    assert.match(calls.at(-1).t,/result-B-/);
    const before=await api('room');
    await stop();await start();
    assert.deepEqual((await api('room')).items,before.items);
    assert.equal((await api('room?hidden=true')).total,conversation.total);
    await command('restore',{through:conversation.lastId});
    assert.equal((await api('room')).hiddenCount,0);
    const after=await until(async()=>{const r=await api('room');return !r.pending.length&&r;},'未补发定时消息',73000);
    const replies=after.items.filter(i=>i.round===keep&&i.kind==='reply');
    assert.equal(replies.length,1);assert(replies[0].time>=replies[0].due);
    assert(!after.items.some(i=>i.round===cancel&&i.kind==='reply'));
    await stop();await start();await delay(500);
    assert.deepEqual((await api('room')).items,after.items);
    assert.equal(calls.length,n+1);
    assert.deepEqual(unexpected,[]);
    console.log('PASS · 真正等待 1 分钟、分批取消、释放名额、重启恢复、只投递一次');
  }finally{
    await stop();await new Promise(r=>mock.close(r));fs.rmSync(tmp,{force:true,recursive:true,maxRetries:4});
  }
}
main().catch(e=>{console.error(e);process.exitCode=1});
