// Run against the local fixture server created by smoke.ps1.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const http = require('node:http');
const delay = ms => new Promise(resolve => setTimeout(resolve, ms));
const base = process.env.EVO_DATA_DIR;
const gatePath = (key, ext) => path.join(base, 'gate-' + key + ext);
const release = key => fs.writeFileSync(gatePath(key, '.release'), '');

function api(route, data) {
    return new Promise((resolve, reject) => {
        const req = http.request('http://127.0.0.1:47831/api/' + route, {
            method: data ? 'POST' : 'GET',
            headers: {'X-Evo-Request':'1', 'Content-Type':'application/json'},
        }, res => {
            let body = '';
            res.setEncoding('utf8');
            res.on('data', chunk => body += chunk);
            res.on('end', () => {
                try {
                    if (res.statusCode !== 200) throw Error(route + ' HTTP ' + res.statusCode + ' ' + body);
                    resolve(JSON.parse(body));
                } catch (error) { reject(error); }
            });
        });
        req.on('error', reject);
        req.end(data ? JSON.stringify(data) : undefined);
    });
}

async function waitFor(check, message) {
    const deadline = Date.now() + 20000;
    do {
        const state = (await api('state')).state;
        if (check(state)) return state;
        await delay(80);
    } while (Date.now() < deadline);
    throw Error(message);
}

async function main() {
    const state = await api('state');
    assert.equal(state.project, 'fixture-project');
    assert.ok(base && fs.existsSync(base));
    for (const [name, position, stage] of [
        ['后端','实现接口',1], ['测试','设计测试',1], ['文档','校对文档',1], ['验收','复核结果',2],
    ]) await api('member', {name, position, stage, engine:'Codex'});
    const lead = state.state.team.find(m => m.engine === 'Lead');
    const {id} = await api('messages', {message:'@{' + lead.name + '} parallel fixture'});
    const batch = s => s.jobs.filter(j => j.parent === id);
    const keys = ['backend','tests','docs'];
    try {
        const active = await waitFor(s => keys.every(k => fs.existsSync(gatePath(k,'.json'))) &&
            batch(s).filter(j => j.pid && j.status === 'running').length === 3, '三个 Codex 没有同时运行');
        const jobs = batch(active);
        assert.equal(jobs.find(j => j.addressed_as === '验收').status, 'queued');
        assert.equal(jobs.find(j => j.role === 'summary').status, 'queued');
        const hosts = new Set(jobs.filter(j => j.pid).map(j => j.pid));
        assert.equal(hosts.size, 3);
        const children = keys.map(k => JSON.parse(fs.readFileSync(gatePath(k,'.json'),'utf8')));
        assert.equal(new Set(children.map(c => c.pid)).size, 3);
        for (const [i, title] of ['实现接口','设计测试','校对文档'].entries()) assert.ok(children[i].prompt.includes(title));

        const second = await api('messages', {message:'@后端 second task'});
        await api('control', {action:'pause'});
        release('docs');
        const waiting = await waitFor(s => batch(s).some(j => j.output === 'finished docs'), '首个成员未收尾');
        assert.equal(waiting.mode, 'pausing');
        assert.equal(waiting.jobs.find(j => j.id === second.id).status, 'queued');
        release('tests');
        release('backend');
        await waitFor(s => s.mode === 'paused', '没有等到所有运行中成员收尾');
        await api('control', {action:'resume'});
        const result = await waitFor(s => batch(s).every(j => j.status === 'done') &&
            s.jobs.find(j => j.id === second.id)?.status === 'done', '复核或汇总未完成');
        const reviewer = batch(result).find(j => j.addressed_as === '验收');
        assert.ok(keys.every(k => reviewer.output.includes('finished ' + k)));
        const summary = batch(result).find(j => j.role === 'summary');
        assert.ok(summary.output.includes('复核结果') && keys.every(k => summary.output.includes('finished ' + k)));
        console.log('PASS: three concurrent Codex processes, position prompts, ordered handoff, pause and summary.');
    } finally {
        keys.forEach(release);
    }
}
main().catch(error => { console.error(error); process.exitCode = 1; });
