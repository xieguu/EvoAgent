// node tests/studio.cjs [absolute/path/to/evoagent]
// Run alone (ports 47831 and 47832). A second invocation of this file is the
// fake Codex / Claude process. No provider account or network access is needed.
'use strict';
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { randomUUID } = require('node:crypto');
const { spawn, execFileSync } = require('node:child_process');
const { setTimeout: delay } = require('node:timers/promises');

async function until(probe, message, timeout = 30000) {
    const limit = Date.now() + timeout;
    do {
        const value = await probe();
        if (value) return value;
        await delay(60);
    } while (Date.now() < limit);
    throw Error(message);
}

// The two writers wait for each other's arrival. This proves overlap without
// relying on wall-clock thresholds, and fails if either sees its sibling's edit.
async function fixture() {
    let prompt = '';
    process.stdin.setEncoding('utf8');
    for await (const chunk of process.stdin) prompt += chunk;
    const kind = /\[EvoAgent:(spec|design|logic|review)\]/.exec(prompt)?.[1];
    const scenario = /STUDIO_(OK|CONFLICT|RETRY|CANCEL|BROKEN|MUTATE|CRASH)/.exec(prompt)?.[1];
    assert(kind && scenario, 'Missing task identity or edited instruction');
    const codex = process.argv.includes('exec');
    const writes = ['design', 'logic'].includes(kind);
    const permission = codex ? (writes ? 'workspace-write' : 'read-only') : (writes ? 'acceptEdits' : 'plan');
    assert(process.argv.includes(permission), 'Incorrect CLI permissions for ' + kind);
    const flag = name => path.join(process.env.EVO_DATA_DIR, 'fixture-' + scenario + '-' + name);
    const mark = name => fs.writeFileSync(flag(name), process.cwd());
    const arrived = name => fs.existsSync(flag(name));
    const read = name => fs.readFileSync(name, 'utf8').trim();
    let response = 'verified ' + kind;
    if (writes) {
        assert.equal(read('ui.txt'), 'base');
        assert(!fs.existsSync('logic.txt'));
        assert(!fs.existsSync('private-note.txt'));
        const retry = arrived(kind);
        mark(kind);
        await until(() => arrived('design') && arrived('logic'), 'Writers did not run concurrently', 12000);
        if (scenario === 'RETRY' && kind === 'logic' && !retry) throw Error('intentional fixture failure');
        const file = kind === 'design' || scenario === 'CONFLICT' ? 'ui.txt' : 'logic.txt';
        fs.writeFileSync(file, kind + '\n');
        if (scenario === 'BROKEN' && kind === 'logic' && retry) {
            assert.match(prompt, /REPAIR_THE_CHECK/);
            assert.match(prompt, /node --test/);
        } else if (kind === 'logic' && ['BROKEN', 'MUTATE'].includes(scenario)) {
            fs.writeFileSync('test-mode.txt', scenario + '\n');
        }
    } else if (kind === 'review') {
        assert.equal(read('ui.txt'), 'design');
        assert.equal(read('logic.txt'), 'logic');
        response = 'EVO_INTEGRATED_BOTH';
    }
    if ((kind === 'spec' && scenario === 'CANCEL') || (kind === 'review' && scenario === 'CRASH')) {
        mark('begun');
        await until(() => arrived('release'), 'Missing fixture release', 15000);
    }
    const emit = value => console.log(JSON.stringify(value));
    if (codex) {
        emit({type: 'item.completed', item: {type: 'agent_message', text: response}});
        emit({type: 'turn.completed', usage: {input_tokens: 4, output_tokens: 2}});
    } else {
        emit({type: 'result', is_error: false, result: response, usage: {input_tokens: 5, output_tokens: 2}});
    }
}

const base = 'http://127.0.0.1:47832/api/';
async function request(route, body) {
    return fetch(base + route, {
        method: body ? 'POST' : 'GET',
        headers: {'X-Evo-Request': '1', 'Content-Type': 'application/json'},
        body: body ? JSON.stringify(body) : undefined,
        signal: AbortSignal.timeout(15000),
    });
}
async function api(route, body) {
    const res = await request(route, body);
    const json = await res.json();
    assert(res.ok, route + ' ' + json.error);
    return json;
}
async function denied(route, body) {
    const res = await request(route, body);
    assert.equal(res.status, 400, route + ' should reject the operation');
    assert((await res.json()).error);
}
const task = (run, kind) => run.tasks.find(t => t.kind === kind);
const entries = run => run.tasks.map(({id, instruction, member_id, depends_on}) => ({id, instruction, member_id, depends_on}));
const edit = (run, op, tasks = entries(run)) => ({op, id: run.id, version: run.version, tasks});
async function inspect(prefix, id) {
    const {state} = await api(prefix + 'state');
    const run = state.studio.find(r => r.id === id);
    assert(run, 'Missing saved run ' + id);
    const job = kind => state.jobs.find(j => j.id === task(run, kind).jobs.at(-1));
    return {run, job, jobs: state.jobs};
}
async function finish(prefix, id, expected = 'done') {
    const result = await until(async () => {
        const snapshot = await inspect(prefix, id);
        return ['done', 'failed', 'interrupted', 'cancelled'].includes(snapshot.run.status) && snapshot;
    }, 'Run ' + id + ' never reached a terminal state', 60000);
    const errors = result.jobs.filter(j => j.parent === id && j.error).map(j => j.error).join('\n');
    assert.equal(result.run.status, expected, result.run.error + '\n' + result.run.report + '\n' + errors);
    return result;
}
async function artifact(prefix, run) {
    const res = await request(prefix + 'studio/' + run.id + '/download');
    assert.equal(res.status, 200);
    assert.match(res.headers.get('content-disposition') || '', /attachment/i);
    return Buffer.from(await res.arrayBuffer());
}

async function demo() {
    assert.equal((await fetch(base + 'demo/state')).status, 403);
    const initial = await api('demo/state');
    assert.equal(initial.sandbox, true);
    assert.deepEqual(initial.state.studio, []);
    const plan = {op: 'plan', goal: '做一个名为「星空之夜」的 37 分钟专注计时器', demo: true, edit: false, repair_demo: true, check: 'diff'};
    await denied('demo/studio', {...plan, demo: false});
    await denied('demo/studio', {...plan, edit: true});
    await denied('demo/studio', {...plan, check: 'node'});
    const {id} = await api('demo/studio', plan);
    const {run} = await inspect('demo/', id);
    assert.equal(run.status, 'draft');
    const tasks = entries(run);
    tasks.find(t => t.id === 'spec').instruction = '记录标题和分钟数，保留用户的输入';
    await api('demo/studio', edit(run, 'save', tasks));
    await denied('demo/studio', edit(run, 'start')); // stale tab
    const {run: saved} = await inspect('demo/', id);
    assert.deepEqual(entries(saved), tasks);
    await api('demo/studio', edit(saved, 'start'));
    await denied('demo/studio', edit(saved, 'start')); // no repeated work on double submit
    const {run: done, jobs} = await finish('demo/', id);
    assert.equal(task(done, 'design').jobs.length, 1);
    assert.equal(task(done, 'logic').jobs.length, 2);
    assert.deepEqual(new Set(jobs.map(j => j.actor)), new Set(['Codex', 'Claude', 'Agy']));
    const html = (await artifact('demo/', done)).toString('utf8');
    assert.match(html, /星空之夜/);
    assert.match(html, /37/);
    assert.doesNotMatch(html, /\{\{(?:minutes|title)\}\}|<(?:script|link)\b[^>]+(?:src|href)=["']https?:/i);
    console.log('PASS · 免配置隔离演示、旧版计划、重复投递、定向返工和可下载的 HTML');
}

async function project(root, data, git, restart) {
    await api('setup', {project_root: root});
    assert.deepEqual((await api('state')).state.studio, []);
    for (const [id, name, engine] of [['lead-1', 'Spec', 'Codex'], ['worker-1', 'UI', 'Codex'], ['worker-2', 'Logic', 'Claude']]) {
        await api('member', {id, name, engine, profile: {entry: __filename}});
    }
    const policy = permission => api('room/settings', {
        requestId: randomUUID(),
        policy: {mode: 'task', schedule: 'staged', permission, curlWrite: false, curlRead: false, followups: false, network: false},
    });
    const plan = async scenario => {
        const {id} = await api('studio', {
            op: 'plan', goal: '更新界面与逻辑，增加验证', demo: false, edit: true,
            repair_demo: false, check: ['OK', 'BROKEN', 'MUTATE'].includes(scenario) ? 'node' : 'diff',
        });
        const {run} = await inspect('', id);
        const tasks = entries(run).map(t => ({
            ...t, member_id: t.id === 'logic' ? 'worker-2' : 'worker-1',
            instruction: 'STUDIO_' + scenario + ' ' + t.instruction,
        }));
        return edit(run, 'start', tasks);
    };
    const original = git('status', '--porcelain');
    const baseCommit = git('rev-parse', 'HEAD').trim();
    const start = await plan('OK');
    const invalid = async change => {
        const copy = structuredClone(start);
        copy.op = 'save';
        change(copy.tasks);
        await denied('studio', copy);
    };
    await invalid(tasks => {tasks[0].id = tasks[1].id;});
    await invalid(tasks => {tasks[0].member_id = 'unknown';});
    await invalid(tasks => {tasks.find(t => t.id === 'spec').depends_on = ['review'];});
    await invalid(tasks => {tasks.find(t => t.id === 'review').depends_on = ['missing'];});
    await policy('read');
    await denied('studio', start);
    assert.equal((await api('state')).state.jobs.length, 0);
    await policy('ask');
    await api('studio', start);
    const ok = await finish('', start.id);
    assert.equal(ok.run.base, baseCommit);
    assert.notEqual(ok.job('design').workspace, ok.job('logic').workspace);
    assert.match(ok.job('review').output, /EVO_INTEGRATED_BOTH/);
    assert.match(ok.run.report, /node --test .*退出码 0/);
    const patch = await artifact('', ok.run);
    assert.match(patch.toString(), /\+design/);
    assert.match(patch.toString(), /\+logic/);
    git('apply', '--check', '-p1', '-', patch); // check only, never apply to the project
    // Corrupt only our temporary copy. Downloads must use verified bytes from redb.
    const disk = path.join(data, 'studio', String(ok.run.id), 'delivery-' + ok.run.check_job + '.patch');
    assert.deepEqual(fs.readFileSync(disk), patch);
    fs.writeFileSync(disk, 'changed after acceptance\n');
    assert.deepEqual(await artifact('', ok.run), patch);
    console.log('PASS · 计划校验、权限收紧、并行隔离、下游可见双方改动、集成测试和补丁');

    // A convincing model reply cannot replace test evidence. Even exit code 0
    // is insufficient if the test changed the candidate that was checked.
    for (const scenario of ['BROKEN', 'MUTATE']) {
        const negative = await plan(scenario);
        await api('studio', negative);
        const rejected = await finish('', negative.id, 'failed');
        assert(rejected.run.tasks.every(t => t.status === 'done'));
        assert.match(rejected.job('review').output, /EVO_INTEGRATED_BOTH/);
        const check = rejected.jobs.find(j => j.id === rejected.run.check_job);
        assert.equal(check.status, 'failed');
        assert.match(rejected.run.report, scenario === 'BROKEN'
            ? /node --test .*退出码 [1-9]/ : /测试改动了候选版本[\s\S]*node --test .*退出码 0/);
        assert(!rejected.run.artifact);
        await denied('studio/' + negative.id + '/download');
        if (scenario === 'BROKEN') {
            await denied('studio', {op:'rework', id:negative.id, task_id:'review'});
            await api('studio', {op:'rework', id:negative.id, task_id:'logic', feedback:'REPAIR_THE_CHECK'});
            const fixed = await finish('', negative.id);
            for (const kind of ['spec', 'design']) assert.deepEqual(task(fixed.run,kind).jobs, task(rejected.run,kind).jobs);
            for (const kind of ['logic','review']) assert.equal(task(fixed.run,kind).jobs.length,2);
            assert(fixed.run.artifact);
            console.log('PASS · 指定成员凭失败证据返工，仅重跑相关分支及下游');
        }
    }
    console.log('PASS · CLI 均成功时，实际测试失败或测试改动了候选文件仍会阻止交付');

    const conflict = await plan('CONFLICT');
    await api('studio', conflict);
    const failed = await finish('', conflict.id, 'failed');
    for (const kind of ['design', 'logic']) {
        const file = path.join(failed.job(kind).workspace, 'ui.txt');
        assert.equal(fs.readFileSync(file, 'utf8').trim(), kind);
    }
    assert(!failed.run.artifact);
    assert(!(await request('studio/' + conflict.id + '/download')).ok);

    const retry = await plan('RETRY');
    await api('studio', retry);
    const first = await finish('', retry.id, 'failed');
    assert.equal(task(first.run, 'review').jobs.length, 0);
    await api('studio', {op: 'retry', id: retry.id});
    const second = await finish('', retry.id);
    assert.deepEqual(task(second.run, 'design').jobs, task(first.run, 'design').jobs);
    assert.equal(task(second.run, 'logic').jobs.length, 2);
    assert.match(second.job('review').output, /EVO_INTEGRATED_BOTH/);

    const cancel = await plan('CANCEL');
    await api('studio', cancel);
    await until(() => fs.existsSync(path.join(data, 'fixture-CANCEL-begun')), 'Fixture did not start');
    await api('studio', {op: 'cancel', id: cancel.id});
    fs.writeFileSync(path.join(data, 'fixture-CANCEL-release'), '');
    const stopped = await finish('', cancel.id, 'cancelled');
    assert(!stopped.run.artifact);
    assert(!task(stopped.run, 'design').jobs.length && !task(stopped.run, 'logic').jobs.length);
    console.log('PASS · 冲突保留双方原件、上游失败阻塞、局部重试和取消');

    // Simulate an abrupt app exit during review. An interrupted model call
    // requires an explicit retry, which must preserve both successful writers.
    const crash = await plan('CRASH');
    await api('studio', crash);
    await until(() => fs.existsSync(path.join(data, 'fixture-CRASH-begun')), 'Review did not start');
    const before = await inspect('', crash.id);
    assert.equal(before.job('review').status, 'running');
    await restart();
    const recovered = await finish('', crash.id, 'interrupted');
    assert.equal(recovered.job('review').status, 'interrupted');
    assert.equal(recovered.job('review').id, before.job('review').id);
    await api('control', {action: 'resume'});
    assert.deepEqual(await artifact('', ok.run), patch);
    assert.equal((await api('state')).state.jobs.length, before.jobs.length);
    await api('studio', {op: 'retry', id: crash.id});
    const resumed = await finish('', crash.id);
    for (const kind of ['spec', 'design', 'logic']) {
        assert.deepEqual(task(resumed.run, kind).jobs, task(before.run, kind).jobs);
    }
    assert.equal(task(resumed.run, 'review').jobs.length, 2);
    assert.equal(git('status', '--porcelain'), original);
    assert.equal(git('rev-parse', 'HEAD').trim(), baseCommit);
    assert.equal(fs.readFileSync(path.join(root, 'note.txt'), 'utf8'), 'local changes\n');
    assert.equal(fs.readFileSync(path.join(root, 'private-note.txt'), 'utf8'), 'untracked\n');
    console.log('PASS · 强制中断后仅手动恢复、已验收快照跨重启不变、保留项目原有更改');
}

async function main() {
    const repo = path.resolve(__dirname, '..');
    const exe = path.resolve(process.argv[2] || path.join(repo, 'runtime', 'win-x64', 'evoagent.exe'));
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'evo-studio-'));
    const root = path.join(tmp, '中文 项目');
    const data = path.join(tmp, 'data');
    const cfg = path.join(tmp, 'config.json');
    const env = {
        HOME: tmp, USERPROFILE: tmp, TMPDIR: tmp, TEMP: tmp, TMP: tmp,
        CODEX_HOME: path.join(tmp, '.codex'), EVO_CONFIG: cfg, EVO_DATA_DIR: data,
        GIT_CONFIG_NOSYSTEM: '1', GIT_CONFIG_GLOBAL: path.join(tmp, '.gitconfig'), GIT_TERMINAL_PROMPT: '0',
    };
    for (const name of ['PATH', 'SystemRoot', 'SystemDrive', 'PATHEXT', 'WINDIR', 'ComSpec']) {
        if (process.env[name]) env[name] = process.env[name];
    }
    const git = (...args) => {
        const input = Buffer.isBuffer(args.at(-1)) ? args.pop() : undefined;
        return execFileSync('git', args, {cwd: root, env, encoding: 'utf8', input});
    };
    let child;
    async function start() {
        // Wait for this process to bind both ports before making any requests.
        child = spawn(exe, ['--launch'], {cwd: repo, env, stdio: ['ignore', 'pipe', 'pipe']});
        let log = '', spawnError;
        child.on('error', error => {spawnError = error;});
        child.stdout.on('data', chunk => {log += chunk;});
        child.stderr.on('data', chunk => {log += chunk;});
        await until(() => {
            if (spawnError) throw spawnError;
            if (child.exitCode !== null || child.signalCode) throw Error('Server exited: ' + log);
            return log.includes('http://127.0.0.1:47832/');
        }, 'EvoAgent did not start');
    }
    async function stop() {
        if (child?.pid && child.exitCode === null && !child.signalCode) {
            const stopped = new Promise(resolve => child.once('exit', resolve));
            child.kill('SIGKILL');
            await stopped;
        }
    }
    async function restart() {
        await stop();
        // Let any surviving fixture exit on Unix. The retried call sees the
        // same release flag immediately and won't block a second time.
        fs.writeFileSync(path.join(data, 'fixture-CRASH-release'), '');
        await start();
    }
    try {
        fs.mkdirSync(root);
        git('init', '-q');
        fs.writeFileSync(path.join(root, '.gitignore'), '/@*/\n');
        fs.writeFileSync(path.join(root, 'note.txt'), 'base\n');
        fs.writeFileSync(path.join(root, 'ui.txt'), 'base\n');
        fs.writeFileSync(path.join(root, 'integration.test.cjs'), [
            "const fs = require('node:fs'), assert = require('node:assert/strict');",
            "assert.equal(fs.readFileSync('ui.txt', 'utf8').trim(), 'design');",
            "assert.equal(fs.readFileSync('logic.txt', 'utf8').trim(), 'logic');",
            "const mode = fs.existsSync('test-mode.txt') && fs.readFileSync('test-mode.txt', 'utf8').trim();",
            "if (mode === 'BROKEN') throw Error('intentional verification failure');",
            "if (mode === 'MUTATE') fs.writeFileSync('ui.txt', 'changed by test\\n');",
        ].join('\n'));
        git('add', '.');
        git('-c', 'user.name=Fixture', '-c', 'user.email=fixture@example.invalid', 'commit', '-qm', 'seed');
        fs.writeFileSync(path.join(root, 'note.txt'), 'local changes\n');
        fs.writeFileSync(path.join(root, 'private-note.txt'), 'untracked\n');

        await start();
        await demo();
        assert(!fs.existsSync(cfg), 'Demo must not bind the real project');
        await project(root, data, git, restart);
    } finally {
        await stop();
        fs.rmSync(tmp, {recursive: true, force: true, maxRetries: 5});
    }
}

(process.argv[2] === 'exec' || process.argv[2] === '-p' ? fixture() : main())
    .catch(error => {console.error(error); process.exitCode = 1;});
