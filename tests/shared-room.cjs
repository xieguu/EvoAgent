// Windows integration test. Uses only a temporary project, local API and CLI fixtures.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const os = require('node:os');
const http = require('node:http');
const net = require('node:net');
const {randomUUID} = require('node:crypto');
const {spawn, spawnSync} = require('node:child_process');
const delay = ms => new Promise(resolve => setTimeout(resolve, ms));

async function cliFixture() {
    let prompt = '';
    process.stdin.setEncoding('utf8');
    for await (const chunk of process.stdin) prompt += chunk;
    const output = value => console.log(JSON.stringify(value));
    if (process.argv.includes('exec')) {
        if (prompt.includes('ROOM-WAIT-EXTERNAL')) {
            output({type:'fixture.checking_files'});
            while (!fs.existsSync(path.join(process.env.EVO_DATA_DIR, 'release'))) await delay(100);
        }
        output({type:'item.completed', item:{type:'agent_message',text:'接口检查完成\n请回应：@阿澈 请核对测试。'}});
        output({type:'turn.completed', usage:{input_tokens:2,output_tokens:2}});
    } else {
        output({type:'result', is_error:false, result:prompt.includes('接口检查完成') ?
            '已看到小羽的检查结果，测试通过。' : '缺少前序回复',usage:{input_tokens:1,output_tokens:2}});
    }
}
async function until(check, message, timeout=30000) {
    const end=Date.now()+timeout;
    do { const value=await check(); if(value)return value; await delay(180); } while(Date.now()<end);
    throw Error(message);
}
async function available(port) {
    const server=net.createServer();
    await new Promise((resolve,reject)=>server.once('error',reject).listen(port,'127.0.0.1',resolve));
    await new Promise(resolve=>server.close(resolve));
}
async function test(){
    const direct=process.argv[2];
    assert(direct || process.platform==='win32','请传入已编译的服务路径');
    await available(47831);await available(47832);
    const repo=path.join(__dirname,'..'),tmp=fs.mkdtempSync(path.join(os.tmpdir(),'evo-room-'));
    const project=path.join(tmp,'project'),data=path.join(tmp,'data'),config=path.join(tmp,'cfg.json');
    fs.mkdirSync(project);
    const mock=http.createServer(async(req,res)=>{
        let text='';for await(const part of req)text+=part;
        const envelope={request:JSON.parse(text).messages[1].content};
        const result=envelope.request.includes('任务快照')?'统筹已读取任务快照。':
            envelope.request.includes('测试通过')?'统筹已收到开发和测试回复。':'缺少上下文';
        res.setHeader('Content-Type','application/json');
        res.end(JSON.stringify({choices:[{message:{content:result}}],usage:{prompt_tokens:5,completion_tokens:2}}));
    });
    await new Promise(resolve=>mock.listen(0,'127.0.0.1',resolve));
    const cfg=JSON.parse(fs.readFileSync(path.join(repo,'config.example.json'),'utf8'));
    Object.assign(cfg,{project_root:project,api_endpoint:'http://127.0.0.1:'+mock.address().port+'/v1/chat/completions',
        api_model:'fixture',api_key_env:'',codex_path:__filename,claude_path:__filename,task_timeout_secs:150});
    fs.writeFileSync(config,JSON.stringify(cfg));
    const env={...process.env,EVO_DATA_DIR:data,EVO_CONFIG:config,CODEX_HOME:path.join(tmp,'fixture-codex')};
    const base='http://127.0.0.1:47832/api/';
    let launcher;
    function start(){launcher=direct?spawn(path.resolve(direct),['--launch'],{cwd:repo,env,stdio:'inherit'}):spawn(process.env.ComSpec,['/d','/c','Start.bat','-NoBrowser'],{cwd:repo,env,stdio:'inherit'});}
    async function stop(){
        if(!launcher || launcher.exitCode!==null)return;
        const exit=new Promise(resolve=>launcher.once('exit',resolve));
        if(direct)launcher.kill();else spawnSync('taskkill.exe',['/pid',String(launcher.pid),'/t','/f'],{stdio:'ignore'});await exit;
    }
    async function api(route,payload){
        const response=await fetch(base+route,{method:payload?'POST':'GET',
            headers:{'X-Evo-Request':'1','Content-Type':'application/json'},body:payload?JSON.stringify(payload):undefined});
        if(!response.ok)throw Error(route+' '+response.status+' '+await response.text());
        return response.status===204?null:response.json();
    }
    const ready=()=>until(async()=>{if(launcher.exitCode!==null)throw Error('启动器提前退出');
        try{return (await api('room')).items;}catch{return false;}},'会话服务未启动');
    try {
        start();await ready();
        assert.equal((await api('room')).minutes,5);
        assert.equal((await fetch(base+'room')).status,403);
        const disallowed=await fetch(base+'room',{headers:{'X-Evo-Request':'1','Origin':'http://example.invalid'}});
        assert.equal(disallowed.status,403);
        await api('member',{id:'lead-1',name:'星野',stage:3});
        await api('member',{id:'worker-2',name:'阿澈',stage:2});
        await api('room/settings',{requestId:randomUUID(),policy:{mode:'discussion',schedule:'staged',permission:'ask',curlWrite:false,followups:true}});
        const topic={requestId:randomUUID(),text:'请一起检查接口和测试。',target:'*'};
        await Promise.all([api('room/message',topic),api('room/message',topic)]);
        const discussed=await until(async()=>{const r=await api('room');return r.pending.length===0 && r;},'讨论未完成');
        assert.equal(discussed.items.filter(i=>i.author==='@阿澈').length,2);
        assert.equal(discussed.items.filter(i=>i.kind==='user').length,1);
        assert(discussed.items.some(i=>i.text==='已看到小羽的检查结果，测试通过。'));
        assert(discussed.items.some(i=>i.text==='统筹已收到开发和测试回复。'));
        const j=await api('messages',{message:'@小羽 ROOM-WAIT-EXTERNAL',edit:false});
        await until(async()=>(await api('log/'+j.id)).events.some(e=>e.text.includes('fixture.checking_files')),'未收到 CLI 流事件');
        await api('room/settings',{requestId:randomUUID(),enabled:true,minutes:1});
        // No browser or API polling during this interval.
        await delay(62500);
        const r=await api('room');
        assert(r.items.some(i=>i.kind==='snapshot'&&i.text.includes('#'+j.id)&&i.text.includes('fixture.checking_files')));
        fs.writeFileSync(path.join(data,'release'),'ok');
        await until(async()=>(await api('room')).items.some(i=>i.kind==='report'&&i.text==='统筹已读取任务快照。'),'缺少真实的统筹回复');
        await api('room/settings',{requestId:randomUUID(),enabled:false,minutes:5});
        const before=await api('room');await stop();start();await ready();
        const after=await api('room');assert.deepEqual(after.items,before.items);assert.equal(after.enabled,false);
        console.log('PASS · 共有会话、成员互答、后台定时汇报和重启恢复');
    } finally {await stop();await new Promise(resolve=>mock.close(resolve));fs.rmSync(tmp,{recursive:true,force:true});}
}
(process.argv.includes('exec') || process.argv.includes('-p') ? cliFixture() : test()).catch(e=>{console.error(e);process.exitCode=1;});
