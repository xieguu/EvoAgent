// Local protocol fixtures for Windows smoke testing. No external connections.
const http = require('node:http');
const fs = require('node:fs');
const path = require('node:path');
if (process.argv[2] === 'coordinator') {
    const server = http.createServer((req,res) => {
        let body = '';
        req.setEncoding('utf8');
        req.on('data',chunk=>body+=chunk);
        req.on('end',()=>{
            const input=JSON.parse(body);
            const state=JSON.parse(input.messages[1].content);
            const plan={reply:'fixture summary',assignments:state.role==='direct'
                ? ['@{Blue Fox} check fixture','@墨尺 examine fixture'] : []};
            if(state.role === 'direct' && state.request === 'parallel fixture'){
                plan.assignments=['@验收 check handoff','@后端 GATE-EVO backend','@测试 GATE-EVO tests','@文档 GATE-EVO docs'];
            }
            if(state.role === 'summary') plan.reply=state.prior_results.map(item=>item.status+' '+item.result).join('\n');
            res.writeHead(200,{'Content-Type':'application/json'});
            res.end(JSON.stringify({model:'test-coordinator',choices:[{message:{content:JSON.stringify(plan)}}],usage:{prompt_tokens:12,completion_tokens:8}}));
        });
    });
    server.listen(0,'127.0.0.1',()=>fs.writeFileSync(process.argv[3],String(server.address().port)));
} else {
    let prompt='';
    process.stdin.setEncoding('utf8');
    process.stdin.on('data',chunk=>prompt+=chunk);
    process.stdin.on('end',()=>{
        const send=value=>console.log(JSON.stringify(value));
        const gate=/GATE-EVO ([a-z]+)/.exec(prompt.split('\n前序成员的结果')[0])?.[1];
        const done=()=>{
            if(process.argv.includes('exec')){
                send({type:'item.completed',item:{type:'agent_message',text:gate?'finished '+gate:prompt.includes('check handoff')?prompt:'fixture codex reply'}});
                send({type:'turn.completed',usage:{input_tokens:9,output_tokens:4,cached_input_tokens:2}});
            } else {
                send({type:'result',is_error:false,result:'fixture claude reply',usage:{input_tokens:5,cache_read_input_tokens:2,output_tokens:3},total_cost_usd:0.001});
            }
        };
        if(gate){
            const base=path.join(process.env.EVO_DATA_DIR,'gate-'+gate);
            fs.writeFileSync(base+'.json',JSON.stringify({pid:process.pid,cwd:process.cwd(),prompt}));
            const deadline=Date.now()+30000;
            const timer=setInterval(()=>{
                if(fs.existsSync(base+'.release')){clearInterval(timer);done();}
                else if(Date.now()>deadline){clearInterval(timer);process.exitCode=1;}
            },50);
        } else if(prompt.includes('HOLD-EVO')) {send({type:'fixture.waiting'});setTimeout(done,90000);} else {done();}
    });
}
