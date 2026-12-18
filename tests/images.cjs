// Offline image integration checks. Both the model and file server bind to
// loopback. The environment credential must never be used for custom URLs.
const assert = require('node:assert/strict');
const {randomUUID} = require('node:crypto');
const {spawn} = require('node:child_process');
const fs = require('node:fs');
const http = require('node:http');
const os = require('node:os');
const path = require('node:path');
const {setTimeout:wait} = require('node:timers/promises');
const repo = path.resolve(__dirname, '..');
const exe = path.resolve(process.argv[2] || path.join(repo,'runtime','win-x64','evoagent.exe'));
const base = 'http://127.0.0.1:47832/api/images';
const png = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=','base64');
const secret = randomUUID(), envKey = randomUUID();

async function request(body, id = '') {
    return fetch(base + (id ? '/' + id : ''), {
        method: body ? 'POST' : 'GET',
        headers: {'X-Evo-Request':'1', 'Content-Type':'application/json'},
        body: body && JSON.stringify(body)
    });
}

async function json(body, status=200) {
    const response = await request(body);
    const raw = await response.text();
    assert(!raw.includes(secret) && !raw.includes(envKey), 'Credential leaked in a response');
    assert.equal(response.status, status, raw);
    return JSON.parse(raw);
}

async function main() {
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(),'Evo-images-'));
    const root = path.join(tmp,'临时项目'), data = path.join(tmp,'data'), config = path.join(tmp,'config.json');
    fs.mkdirSync(root);
    const model = 'mock-image';
    let calls = 0, downloads = 0, unexpected = 0, proc;
    const mock = http.createServer(async (req, res) => {
        if (req.url === '/v1/images/generations' && req.method === 'POST') {
            calls++;
            let text = '';
            for await (const chunk of req) text += chunk;
            const body = JSON.parse(text);
            assert.equal(req.headers.authorization, 'Bearer ' + secret);
            assert.deepEqual(body, {prompt:body.prompt, model, n:1});
            res.setHeader('Content-Type','application/json');
            const send = item => res.end(JSON.stringify({data:[item]}));
            switch (body.prompt) {
                case 'base64': return send({b64_json:png.toString('base64')});
                case 'url': return send({url:'/poster'});
                case 'foreign': return send({url:'http://localhost:' + mock.address().port + '/never'});
                case 'redirect': return send({url:'/redirect'});
                case 'bad': return send({b64_json:Buffer.from('<html>error</html>').toString('base64')});
                case 'large': return send({url:'/large'});
                case 'auth':
                    res.writeHead(401);
                    return res.end(JSON.stringify({error:{message:'untrusted server echoed ' + secret}}));
            }
        }
        if (req.method === 'GET') {
            assert.equal(req.headers.authorization, undefined);
            if (req.url === '/poster') {downloads++; res.writeHead(200,{'Content-Type':'image/png'});return res.end(png);}
            if (req.url === '/redirect') {res.writeHead(302,{Location:'/never'});return res.end();}
            if (req.url === '/large') {res.writeHead(200,{'Content-Length':33*1024*1024});return res.end();}
        }
        unexpected++; res.writeHead(404); res.end();
    });
    await new Promise(r => mock.listen(0,'127.0.0.1',r));
    const endpoint = 'http://127.0.0.1:' + mock.address().port + '/v1';
    const api = (prompt, extra = {}) => ({
        mode:'api', request_id:randomUUID(), prompt, endpoint, model, key:secret, confirm:true, ...extra
    });
    async function start() {
        proc = spawn(exe, ['--launch'], {cwd:repo, stdio:'inherit',
            env:{...process.env, CODEX_HOME:path.join(tmp,'none'), EVO_START_ROOT:root, EVO_CONFIG:config,
                EVO_DATA_DIR:data, EVO_START_BROWSER:'', EVO_IMAGE_API_KEY:envKey, NO_PROXY:'127.0.0.1,localhost'}});
        for (let i=0; i<150; i++) {
            assert.equal(proc.exitCode,null,'Cannot launch EvoAgent');
            const state = await fetch(base.replace('/images','/state'), {headers:{'X-Evo-Request':'1'}})
                .then(r=>r.ok?r.json():null).catch(()=>null);
            if (state) {
                assert.equal(path.normalize(state.root.replace(/^\\\\\?\\/,'')),root);
                return;
            }
            await wait(80);
        }
        throw Error('EvoAgent startup timeout');
    }
    async function stop() {
        if (proc && proc.exitCode === null && !proc.signalCode) {
            const exited = new Promise(r=>proc.once('exit',r));
            proc.kill(); await exited;
        }
    }
    try {
        await start();
        assert.equal((await fetch(base)).status,403);
        const defaults = await json();
        assert(defaults.has_env);
        assert.equal(defaults.model,'gpt-image-2.6');
        assert.equal(defaults.items.length,0);
        const demo = {mode:'demo', request_id:randomUUID(), prompt:'星空 <script>alert(1)</script>'};
        const sample = await json(demo);
        assert.equal(sample.mode,'demo');
        const svg = await request(null,sample.id);
        assert.equal(svg.headers.get('content-type'),'image/svg+xml');
        const picture = await svg.text();
        assert(picture.includes('离线模拟') && !picture.includes('<script>'));
        await json(demo,400);
        await json({...demo,request_id:'../traversal'},400);
        await json(api('base64',{confirm:false}),400);
        await json(api('base64',{key:''}),400);
        assert.equal(calls,0);
        const first = api('base64');
        const generated = await json(first);
        await json(first,400);
        assert.equal(calls,1);
        assert.equal(generated.ext,'png');
        const fromUrl = await json(api('url',{endpoint:endpoint+'/images/generations'}));
        for (const row of [generated,fromUrl]) {
            const file = await request(null,row.id);
            assert.equal(file.headers.get('content-type'),'image/png');
            assert.deepEqual(Buffer.from(await file.arrayBuffer()),png);
        }
        assert.equal(downloads,1);
        for (const invalid of ['foreign','bad','redirect','auth','large']) await json(api(invalid),400);
        assert.equal(calls,7);
        assert.equal(unexpected,0);
        assert.equal((await json()).items.length,3);
        for (const id of fs.readdirSync(path.join(data,'images'))) {
            const dir=path.join(data,'images',id);
            for (const file of fs.readdirSync(dir)) {
                const bytes=fs.readFileSync(path.join(dir,file));
                assert(!bytes.includes(secret) && !bytes.includes(envKey),'Credential leaked in image history');
            }
        }
        await stop(); await start();
        assert.equal((await json()).items.length,3);
        await json(first,400);
        assert.equal(calls,7);
        assert.equal((await request(null,generated.id)).status,200);
        console.log('PASS image studio: simulation, confirmation, auth isolation, Base64, same-origin URL, redirects, bounds, persistence and duplicate prevention');
    } finally {
        await stop();
        mock.closeAllConnections();
        await new Promise(r=>mock.close(r));
        fs.rmSync(tmp,{recursive:true,force:true});
    }
}
main().catch(e=>{console.error(e);process.exitCode=1;});
