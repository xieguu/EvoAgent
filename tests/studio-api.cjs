// A curl-only installation. Calls go to a temporary loopback server.
// The fixture responds with the same text file actions the service accepts.
'use strict';
const assert=require('node:assert/strict');
const fs=require('node:fs'),path=require('node:path'),os=require('node:os');
const http=require('node:http');
const {randomUUID}=require('node:crypto');
const {execFileSync,spawn}=require('node:child_process');
const {setTimeout:delay}=require('node:timers/promises');
const repo=path.resolve(__dirname,'..');
const exe=path.resolve(process.argv[2]||path.join(repo,'runtime/win-x64/evoagent.exe'));
const base='http://127.0.0.1:47831/api/';

async function api(route, data, expected=200){
    const res=await fetch(base+route,{
        headers:{'X-Evo-Request':'1','Content-Type':'application/json'},
        method:data?'POST':'GET',body:data?JSON.stringify(data):undefined
    });
    if(route.endsWith('/download') && res.ok)return res.text();
    const result=await res.json();
    assert.equal(res.status,expected,JSON.stringify(result.error));
    return result;
}
async function until(fn){
    for(let i=0;i<400;i++) {
        const value=await fn(); if(value)return value;
        await delay(60);
    }
    throw Error('Timed out waiting for Studio');
}
async function run(){
    const tmp=fs.mkdtempSync(path.join(os.tmpdir(),'evo-api-'));
    const root=path.join(tmp,'project'),cfg=path.join(tmp,'config.json');
    fs.mkdirSync(root);
    const token=randomUUID(),calls=[],errors=[];
    let child,hold,release;
    const blocked=new Promise(done=>{release=done;});
    const server=http.createServer(async(req,res)=>{
        try{
            assert.equal(req.url,'/v1/chat/completions');
            assert.equal(req.headers.authorization,'Bearer '+token);
            let raw='';for await(const chunk of req)raw+=chunk;
            const {model,messages}=JSON.parse(raw);
            assert.equal(model,'gpt-6-luna');
            const task=messages[1].content;
            const kind=/\[EvoAgent:(\w+)\]/.exec(task)?.[1];
            assert(kind);
            calls.push(kind);
            let text='Correctly scoped, no files accessed';
            if(['design','logic'].includes(kind)){
                assert.match(messages[0].content,/"action":"write"/);
                if(hold && kind==='design'){hold='waiting';await blocked;}
                text=JSON.stringify(messages.length===2 ?
                    {action:'write',path:kind+'.txt',content:kind+' via tools\n'} :
                    {action:'finish',answer:'done '+kind});
            }else{
                assert.doesNotMatch(raw,/PRIVATE_LOCAL_NOTE/);
                assert.doesNotMatch(messages[0].content,/"action":"write"/);
            }
            res.setHeader('Content-Type','application/json');
            res.end(JSON.stringify({model,choices:[{message:{content:text}}],usage:{cost_usd:0.01}}));
        }catch(e){errors.push(e);res.writeHead(400);res.end('{}');}
    });
    await new Promise(ok=>server.listen(0,'127.0.0.1',ok));
    try{
        const git=(...args)=>execFileSync('git',args,{cwd:root,stdio:'pipe'});
        git('init','-q');fs.writeFileSync(path.join(root,'note.txt'),'PRIVATE_LOCAL_NOTE');
        git('add','note.txt');git('-c','user.name=fixture','-c','user.email=mock@example.invalid','commit','-qm','base');
        const c=JSON.parse(fs.readFileSync(path.join(repo,'config.example.json')));
        Object.assign(c,{project_root:root,api_endpoint:'http://127.0.0.1:'+server.address().port+'/v1',api_model:'gpt-6-luna',
            codex_path:path.join(tmp,'absent-codex'),claude_path:path.join(tmp,'absent-claude'),api_key_env:'STUDIO_MOCK_KEY'});
        fs.writeFileSync(cfg,JSON.stringify(c));
        child=spawn(exe,[],{cwd:repo,env:{...process.env,EVO_CONFIG:cfg,EVO_DATA_DIR:path.join(tmp,'data'),
            CODEX_HOME:path.join(tmp,'home'),STUDIO_MOCK_KEY:token},stdio:['ignore','pipe','inherit']});
        let ready=false;
        child.stdout.on('data',data=>{ready ||= String(data).includes('127.0.0.1:47831');});
        await until(()=>{assert.equal(child.exitCode,null);return ready;});
        const state=()=>api('state');
        assert.deepEqual((await state()).available,['lead-1']);
        const policy=curlWrite=>api('room/settings',{requestId:randomUUID(),policy:{mode:'task',
            schedule:'staged',permission:'ask',curlWrite,curlRead:false,followups:false,network:false}});
        const plan={op:'plan',goal:'实现文本导出并添加独立验证文件',demo:false,edit:true,check:'diff'};
        const find=async id=>(await state()).state.studio.find(r=>r.id===id);
        async function start(edit){
            const {id}=await api('studio',{...plan,edit});
            const {tasks,version}=await find(id);
            await api('studio',{op:'start',id,version,tasks:tasks.map(({id,instruction,member_id,depends_on})=>
                ({id,instruction,member_id,depends_on}))});
            return id;
        }
        const end=id=>until(async()=>{const r=await find(id);return ['failed','done'].includes(r.status)&&r;});
        await api('studio',plan,400);
        assert.equal(calls.length,0);
        const read=await end(await start(false));
        assert.equal(read.status,'done');assert(!read.artifact);
        await policy(true);
        const ok=await end(await start(true));
        assert.equal(ok.status,'done',ok.error);
        const patch=await api('studio/'+ok.id+'/download');
        assert.match(patch,/\+design via tools/);assert.match(patch,/\+logic via tools/);
        assert(!JSON.stringify(await state()).includes(token));
        assert(!fs.existsSync(path.join(root,'design.txt')));
        assert.deepEqual(calls,['spec','spec','design','design','logic','logic','review']);
        hold=true;
        const id=await start(true);
        await until(()=>hold==='waiting');
        await policy(false);release();
        const failed=await end(id);
        assert.equal(failed.status,'failed');assert(!failed.artifact);
        assert.deepEqual(calls.slice(7),['spec','design']);
        assert.deepEqual(errors,[]);
        console.log('PASS · 仅 curl 时可只读答复，独立授权后能编辑和导出，执行中撤权拦截写入与后续请求');
    }finally{
        release();
        if(child?.pid && child.exitCode===null){
            const exit=new Promise(resolve=>child.once('exit',resolve));child.kill();await exit;
        }
        server.close();
        fs.rmSync(tmp,{recursive:true,force:true,maxRetries:5,retryDelay:100});
    }
}
run().catch(error=>{console.error(error);process.exitCode=1;});
