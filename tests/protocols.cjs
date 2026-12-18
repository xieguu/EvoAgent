// Run against an isolated data store. No API key or external network is needed.
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const http = require('node:http');
const assert = require('node:assert/strict');
const {spawn} = require('node:child_process');
const root = path.resolve(__dirname,'..');
const exe = path.resolve(process.argv[2] || path.join(root,'runtime','win-x64','evoagent.exe'));
const delay = ms=>new Promise(resolve=>setTimeout(resolve,ms));
async function api(route,body) {
    const r=await fetch('http://127.0.0.1:47831/api/'+route,{method:body?'POST':'GET',headers:{'X-Evo-Request':'1','Content-Type':'application/json'},body:body?JSON.stringify(body):undefined});
    const data=await r.json();assert.ok(r.ok,data.error);return data;
}
async function run(){
    // A second service may already own the normal port. Never send it fixture data.
    const temp=fs.mkdtempSync(path.join(os.tmpdir(),'evo06-wire-'));
    const project=path.join(temp,'project'),home=path.join(temp,'codex');
    fs.mkdirSync(project);fs.mkdirSync(home);
    const seen=[],problems=[];
    const gateway=http.createServer((req,res)=>{
        let body='';req.setEncoding('utf8');req.on('data',s=>body+=s);req.on('end',()=>{
            try{
                const b=JSON.parse(body), name=req.url.split('/v1/')[1];seen.push(name);
                assert.equal(b.model,'model-fixture');assert.equal(b.stream,false);
                let answer;
                if(name==='messages'){
                    assert.equal(req.headers['x-api-key'],'fixture-a');assert.equal(req.headers.authorization,undefined);
                    assert.equal(req.headers['anthropic-version'],'2023-06-01');assert.ok(b.max_tokens>0 && Array.isArray(b.messages));
                    assert.ok(!b.messages.some(m=>m.role==='system'));
                    answer={content:[{type:'thinking',thinking:'ignore'},{type:'text',text:'EVO_OK'}],usage:{input_tokens:2,cache_read_input_tokens:1,output_tokens:1}};
                }else{
                    assert.equal(req.headers.authorization,'Bearer fixture-a');assert.equal(req.headers['x-api-key'],undefined);
                    if(name==='responses'){
                        assert.ok(Array.isArray(b.input));assert.equal(b.messages,undefined);
                        answer={status:'completed',output:[{type:'reasoning'},{type:'message',content:[{type:'output_text',text:'EVO_OK'}]}],usage:{input_tokens:3,output_tokens:1,input_tokens_details:{cached_tokens:1}}};
                    }else{assert.equal(name,'chat/completions');assert.ok(Array.isArray(b.messages));answer={choices:[{message:{content:'EVO_OK'}}],usage:{prompt_tokens:3,completion_tokens:1,prompt_tokens_details:{cached_tokens:1}}};}
                }
                res.setHeader('Content-Type','application/json');res.end(JSON.stringify(answer));
            }catch(e){problems.push(e.message);res.writeHead(400);res.end('{"error":{"message":"fixture protocol mismatch"}}');}
        });
    });
    await new Promise(r=>gateway.listen(0,'127.0.0.1',r));
    const base='http://127.0.0.1:'+gateway.address().port+'/cpa/v1';
    const id='test-'+path.basename(temp), cfg=JSON.parse(fs.readFileSync(path.join(root,'config.example.json'),'utf8'));
    Object.assign(cfg,{project_name:id,project_root:project,api_key_env:''});
    const cfgPath=path.join(temp,'config.json');fs.writeFileSync(cfgPath,JSON.stringify(cfg));
    fs.writeFileSync(path.join(home,'config.toml'),"model='model-fixture'\nmodel_provider='local'\nmodel_reasoning_effort='high'\n[model_providers.local]\nbase_url="+JSON.stringify(base)+"\nwire_api='responses'\nenv_key='EVO_FIXTURE_KEY'\n");
    const child=spawn(exe,[],{cwd:root,env:{...process.env,EVO_DATA_DIR:path.join(temp,'data'),CODEX_HOME:home,EVO_CONFIG:cfgPath,EVO_FIXTURE_KEY:'fixture-a'},stdio:'ignore'});
    let spawnError;child.on('error',e=>spawnError=e);
    async function finish(id){
        for(let i=0;i<150;i++){const job=(await api('state')).state.jobs.find(j=>j.id===id);if(job?.ended){assert.equal(job.status,'done',job.error);assert.equal(job.output,'EVO_OK');assert.equal(job.usage.cached,1);return job;}await delay(120);}
        throw Error('fixture timed out');
    }
    try{
        let ready;
        for(let i=0;i<80;i++){if(spawnError)throw spawnError;if(child.exitCode!==null)throw Error('service exited');try{ready=await api('state');break;}catch{await delay(100);}}
        assert.equal(ready?.project,id,'port already in use or service did not start');
        assert.equal(ready.version,JSON.parse(require('node:fs').readFileSync(require('node:path').join(__dirname,'..','Cargo.toml'),'utf8').match(/^version\s*=\s*("[^"]+")/m)[1]));assert.equal(ready.defaults.codex.effort,'high');assert.equal(ready.defaults.api.protocol,'responses');
        assert.ok(!JSON.stringify(ready).includes('fixture-a'));
        await finish((await api('model-test',{id:'lead-1'})).id);
        for(const [protocol,suffix] of [['chat','chat/completions'],['responses','responses'],['anthropic','messages']]){
            await api('member',{id:'worker-1',name:'Wire',engine:'Api',profile:{endpoint:base+'/chat/completions/',model:'model-fixture',protocol}});
            await finish((await api('model-test',{id:'worker-1'})).id);
            await finish((await api('messages',{message:'@Wire hello'})).id);
            assert.deepEqual(seen.slice(-2),[suffix,suffix]);
        }
        assert.deepEqual(problems,[]);console.log('PASS: Codex defaults, coordinator, three protocols, real curl transport, member probes and direct tasks.');
    }finally{
        if(child.exitCode===null && !spawnError){const end=new Promise(r=>child.once('exit',r));child.kill();await end;}
        await new Promise(r=>gateway.close(r));fs.rmSync(temp,{recursive:true,force:true,maxRetries:3});
    }
}
run().catch(e=>{console.error(e.message);process.exitCode=1;});
