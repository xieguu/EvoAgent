// This file doubles as a local CLI substitute when invoked with adapter arguments.
const http=require('node:http'),assert=require('node:assert/strict'),fs=require('node:fs'),path=require('node:path');
const opts=process.argv.slice(2);
const plan=JSON.stringify({reply:'planned locally',assignments:['@方法测试 check dispatch']});
function reply(prompt){
    if(prompt.includes('plan-methods') && prompt.includes('本次可派单'))return plan;
    return prompt.includes('EVO_OK')?'EVO_OK':'fixture answer';
}
if(opts.length){
    let data='';process.stdin.setEncoding('utf8');process.stdin.on('data',s=>data+=s);process.stdin.on('end',()=>{
        assert.ok(!opts.some(s=>s.includes('bypass')||s.includes('skip-permissions')));
        const evt=v=>console.log(JSON.stringify(v));
        if(opts.includes('exec')){
            if(opts.includes('deliberate-failure')){evt({type:'turn.failed',error:{message:'fixture model unavailable'}});process.exitCode=1;return;}
            assert.ok(opts.includes('model_provider="agentrouter"')&&opts.includes('model_reasoning_effort="max"')&&opts.includes('gpt-6.2-sol'));
            evt({type:'item.completed',item:{type:'agent_message',text:reply(data)}});
        } else if(opts.includes('--input-format')){
            assert.ok(opts.includes('--sandbox'));evt({event:'result',result:{response:reply(JSON.parse(data).message.content)}});
        } else {
            assert.ok(opts.includes('-p'));evt({type:'result',result:reply(data),is_error:false});
        }
    });
} else run().catch(e=>{console.error(e);process.exitCode=1;});

async function api(route,body){
    const res=await fetch('http://127.0.0.1:47831/api/'+route,{method:body?'POST':'GET',
        headers:{'Content-Type':'application/json','X-Evo-Request':'1'},body:body?JSON.stringify(body):undefined});
    const data=await res.json();assert.ok(res.ok,data.error);return data;
}
async function waitFor(fn){
    for(let i=0;i<250;i++){
        const s=(await api('state')).state,v=fn(s);if(v)return v;
        await new Promise(r=>setTimeout(r,100));
    }
    throw Error('fixture task timeout');
}
async function finish(id,expected='done'){
    const job=await waitFor(s=>s.jobs.find(j=>j.id===id&&j.ended));
    assert.equal(job.status,expected,job.error);return job;
}
async function run(){
    const start=await api('state');assert.equal(start.project,'fixture-project');
    const original=start.state.team.find(m=>m.id==='lead-1');
    const key='local-fixture-token';
    const server=http.createServer((req,res)=>{
        let body='';req.setEncoding('utf8');req.on('data',v=>body+=v);req.on('end',()=>{
            const j=JSON.parse(body);assert.equal(j.model,'api-fixture');
            if(req.headers.authorization!=='Bearer '+key){
                res.writeHead(401,{'Content-Type':'application/json'});
                res.end(JSON.stringify({error:{message:'fixture rejected '+req.headers.authorization}}));return;
            }
            res.writeHead(200,{'Content-Type':'application/json'});
            res.end(JSON.stringify({choices:[{message:{content:reply(j.messages.map(m=>m.content).join('\n'))}}]}));
        });
    });
    await new Promise(r=>server.listen(0,'127.0.0.1',r));
    try{
        const url='http://127.0.0.1:'+server.address().port+'/v1/chat/completions';
        const profile=method=>method==='Api'?{endpoint:url,model:'api-fixture'}:{entry:__filename,model:method==='Codex'?'gpt-6.2-sol':'fixture',provider:method==='Codex'?'agentrouter':'',effort:method==='Codex'?'max':''};
        const params=method=>({engine:method,profile:profile(method),api_key:method==='Api'?key:''});
        const worker=await api('member',{name:'方法测试',...params('Codex')});
        for(const method of ['Codex','Claude','Agy','Api']){
            await api('member',{id:worker.id,name:'方法测试',...params(method)});
            let test=await api('model-test',{id:worker.id});assert.equal((await finish(test.id)).output,'EVO_OK');
            let direct=await api('messages',{message:'@方法测试 hello'});assert.equal((await finish(direct.id)).output,'fixture answer');
            await api('member',{id:original.id,name:original.name,...params(method)});
            test=await api('model-test',{id:original.id});assert.equal((await finish(test.id)).output,'EVO_OK');
            const batch=await api('messages',{message:'@{'+original.name+'} plan-methods'});
            await finish(batch.id);
            await waitFor(s=>s.jobs.some(j=>j.parent===batch.id && j.role==='summary' && j.status==='done'));
        }
        await api('control',{action:'pause'});
        const queued=await api('messages',{message:'@方法测试 queued with earlier credential'});
        const bad='invalid-fixture-token';
        await api('member',{id:worker.id,name:'方法测试',...params('Api'),api_key:bad});
        await api('control',{action:'resume'});
        assert.equal((await finish(queued.id)).output,'fixture answer');
        const denied=await api('model-test',{id:worker.id});
        const reason=(await finish(denied.id,'failed')).error;
        assert.match(reason,/HTTP 401/);assert.ok(!reason.includes(bad));

        const conflict=path.join(start.root,'@保留目录');
        fs.mkdirSync(conflict);
        fs.writeFileSync(path.join(conflict,'keep.txt'),'untouched');
        await assert.rejects(api('member',{id:worker.id,name:'保留目录'}),/目录/);
        assert.equal(fs.readFileSync(path.join(conflict,'keep.txt'),'utf8'),'untouched');
        await api('member',{id:worker.id,name:'方法测试',engine:'Codex',profile:{...profile('Codex'),model:'deliberate-failure'}});
        const failed=await api('model-test',{id:worker.id});assert.match((await finish(failed.id,'failed')).error,/fixture model unavailable/);
        await api('member',{id:worker.id,name:'模型复核',...params('Codex')});
        await api('control',{action:'retry',id:failed.id});
        const retry=await waitFor(s=>s.jobs.find(j=>j.id>failed.id && j.member_id===worker.id && j.role==='probe' && j.ended));
        assert.equal(retry.output,'EVO_OK');
        await waitFor(()=>fs.existsSync(path.join(start.root,'@模型复核','task-'+retry.id+'.json')));
        const file=fs.readFileSync(path.join(start.root,'@模型复核','member.json'),'utf8');
        assert.equal(JSON.parse(file).member.id,worker.id);assert.ok(!file.includes(key));
        assert.ok(!JSON.stringify(await api('state')).includes(key));
        console.log('PASS: four methods for workers and coordinator, real curl auth, model probes, dispatch, rename and retry.');
    }finally{
        await api('member',{id:original.id,name:original.name,engine:original.engine,profile:original.profile});
        await new Promise(r=>server.close(r));
    }
}
