// Offline integration tests for 0.10. Only a temporary Git project and loopback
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
  const tmp=fs.mkdtempSync(path.join(os.tmpdir(),'Evo-10-'));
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

      if(t.includes("重试上限")){respond("请回应：@B 你呢");return;}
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
    const command=(op,v)=>api('room/'+op,{requestId:randomUUID(),...v});
    const stats=await api('system');
    assert(stats.cpu.logical>0 && typeof stats.cpu.percent==='number' && stats.cpu.percent>=0 && stats.cpu.percent<=100);
    for(const item of [stats.memory,...stats.disks])assert(item.total>0&&item.total===item.used+item.free);
    assert(stats.disks.length);
    assert.equal((await fetch(base+'system')).status,403);
    await member('lead-1','L',20,'统筹');await member('worker-1','A',2,'策划');await member('worker-2','B',4,'编辑');
    const nodes=['worker-1','worker-2','lead-1'].map((member,i)=>({member,x:100*i,y:i?120:80,count:i?1:2,prompt:'节点'+i,enabled:true}));
    const canvas={id:randomUUID(),revision:0,name:"视频选题",nodes,edges:[['worker-1','lead-1']]};
    await assert.rejects(command("canvas",{canvas:{...canvas,edges:[...canvas.edges,['lead-1','worker-1']]}}),/环路/);
    await assert.rejects(command("canvas",{canvas:{...canvas,nodes:[nodes[0],nodes[0]]}}),/一次/);
    await command('canvas',{canvas});await assert.rejects(command('canvas',{canvas}),/已在其他页面/);
    await stop();await start();
    const saved=(await api('state')).state.workflows[0];
    assert.deepEqual(saved,{...canvas,revision:1});
    await assert.rejects(send('过期',{canvasId:canvas.id,canvasRevision:0}),/变更/);
    await settings({followups:true});
    const run={canvasId:canvas.id,canvasRevision:1,requestId:randomUUID()};
    await send('制作脚本',run);await send('制作脚本',run);await drain();
    assert.equal(calls.length,4);
    const last=calls.find(c=>c.m==='L'), a=calls.filter(c=>c.m==='A');
    assert.equal(a.length,2);assert.match(a[1].t,/result-A-/);assert.match(last.t,/节点2/);
    assert.equal((last.t.match(/result-A-/g)||[]).length,2);
    assert(!last.t.includes('result-B-'));assert(!a[1].t.includes('result-B-'));
    assert.deepEqual((await api('state')).state.team.map(m=>m.stage),[20,2,4]);
    console.log('PASS · 系统资源、接口保护、工作流校验、持久化、上游上下文隔离和任务去重');
    await command("remove-canvas",{canvasId:canvas.id,canvasRevision:1});
    assert.deepEqual((await api("state")).state.workflows,[]);
    const answerCounts={'worker-1':2,'worker-2':1,'lead-1':0};
    for(const invalid of [{wrong:1},{'worker-2':5},{'worker-2':-1},{'worker-1':0,'worker-2':0,'lead-1':0}]){
      await assert.rejects(send('invalid',{answerCounts:invalid}));
    }
    await assert.rejects(send('invalid',{mode:'task',answerCounts}));
    await assert.rejects(send('invalid',{target:'lead-1',answerCounts}));
    const requestId=randomUUID();
    await send("重试上限",{answerCounts,requestId});await drain();
    assert.deepEqual(calls.slice(4).map(c=>c.m),['A','B','A']);
    const selected=(await jobs()).filter(j=>j.delivery.round===requestId);
    assert.deepEqual(selected.map(j=>[j.delivery.pass,j.delivery.passes]),[[1,2],[1,1],[2,2]]);
    assert(selected.every(j=>!j.delivery.allow_invite));
    const timed=randomUUID();
    await send("定时测试",{requestId:timed,delayMinutes:1,answerCounts});
    const due=(await jobs()).filter(j=>j.delivery.round===timed).map(j=>j.delivery.due>0);
    assert.deepEqual(due,[false,true,true]);await command('cancel',{round:timed});
    assert.deepEqual(unexpected,[]);
    console.log('PASS · 不同回答次数、跳过、任务限制、自动追问上限和每人最后一轮定时');
  }finally{
    await stop();await new Promise(r=>mock.close(r));fs.rmSync(tmp,{force:true,recursive:true,maxRetries:4});
  }
}
main().catch(e=>{console.error(e);process.exitCode=1});
