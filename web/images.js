// Separate interactive tool. Credentials live only in the active password
// field and the current request, never in the shared dashboard state.
(() => {
    'use strict';
    const ideas = [
        ['星际旅行', '一颗巨大的白色行星悬在紫色山脊上方，暮色穿过云海，科幻旅行海报，横向构图，简洁留白。'],
        ['未来城市', '雨后夜色里的未来城市，玻璃天桥映着蓝紫色霓虹，街道反光，电影广角镜头，细腻写实。'],
        ['极简海报', '深蓝色背景上的银色金属折纸飞鸟，柔和顶光与细腻纸纹，瑞士风格极简海报，无文字。'],
    ];
    let active = null, pending = false;
    const size = bytes => bytes < 1048576 ? (bytes / 1024).toFixed(1) + ' KB' : (bytes / 1048576).toFixed(1) + ' MB';
    const label = row => row.mode === 'demo' ? '离线模拟' : 'API 生成';

    window.imageStudio = function imageStudio() {
        queueMicrotask(mount);
        return `<div id="image-studio">
            <div class="pagehead"><h1>图片工坊</h1><p>试用本机模板，或向图片模型发送一条提示词。图片和提示词保存在本机。</p></div>
            <div class="im-layout">
                <section class="panel im-composer">
                    <div class="im-switch" aria-label="生成方式" role="group">
                        <button type="button" id="im-demo" aria-pressed="true">离线模拟</button>
                        <button type="button" id="im-api" aria-pressed="false">真实 API</button>
                    </div>
                    <form id="im-form" autocomplete="off">
                        <div class="im-field">
                            <div class="im-row"><label for="im-prompt">画面描述</label><span id="im-count"></span></div>
                            <textarea id="im-prompt" maxlength="4000" rows="5" required placeholder="写下主体、环境、风格与构图…">${ideas[0][1]}</textarea>
                            <div class="im-ideas">${ideas.map(([name], i) => `<button type="button" data-idea="${i}">${name}</button>`).join('')}</div>
                        </div>
                        <div id="im-config" hidden>
                            <label class="im-field">API 基础地址<input type="url" id="im-endpoint" autocomplete="off" spellcheck="false"></label>
                            <label class="im-field">图片模型<input type="text" maxlength="160" id="im-model" spellcheck="false"></label>
                            <label class="im-field">本次密钥<input id="im-key" type="password" autocomplete="new-password" spellcheck="false" maxlength="4096"></label>
                            <p id="im-key-note"></p>
                        </div>
                        <div class="im-note" id="im-note"></div>
                        <button class="primary im-create" type="submit" id="im-generate" disabled>正在准备…</button>
                    </form>
                    <p id="im-error" class="error" role="alert"></p>
                </section>
                <section class="panel im-output" aria-label="图片预览">
                    <div class="im-row"><h2>预览</h2><span class="pill" id="im-source">等待生成</span></div>
                    <div class="im-stage">
                        <div id="im-placeholder">
                            <svg aria-hidden="true" width="180" height="126" viewBox="0 0 180 126" fill="none">
                                <defs><linearGradient id="im-aurora" x1="0" y1="0" x2="1" y2="1"><stop stop-color="#8af8e4"/><stop offset=".48" stop-color="#7998fe"/><stop offset="1" stop-color="#d2a2ff"/></linearGradient></defs>
                                <circle cx="90" cy="63" r="44" fill="url(#im-aurora)"/>
                                <path d="M53 39C-32 83 45 108 131 61C178 34 155 14 123 21" stroke="#d6e8ff" stroke-width="2" transform="rotate(9 90 63)"/>
                                <path d="M30 9l3.5 10L44 23l-10.5 4L30 37l-4-10-10-4 10-4zM142 82l2 7 7 3-7 2-2 7-3-7-7-2 7-3z" fill="#a1f9e9"/>
                            </svg>
                            <strong>从一个画面开始</strong><span>可以先试用离线模拟</span>
                        </div>
                        <img id="im-preview" alt="" hidden>
                        <div id="im-busy" hidden role="status"><span></span><strong>正在生成…</strong></div>
                    </div>
                    <div class="im-row im-caption">
                        <p id="im-info" aria-live="polite">原图可以直接下载</p>
                        <a class="outline" id="im-download" hidden>下载原图</a>
                    </div>
                </section>
            </div>
            <section class="panel im-history">
                <div class="im-row"><h2>最近生成</h2><button class="flat" type="button" id="im-reload">刷新记录</button></div>
                <div id="im-items"></div>
            </section>
        </div>`;
    };

    function mount() {
        const host = $('image-studio');
        if (!host || host === active?.host) return;
        const prompt = $('im-prompt'), endpoint = $('im-endpoint'), model = $('im-model'), key = $('im-key');
        const submit = $('im-generate'), preview = $('im-preview'), download = $('im-download');
        const state = active = {host, refresh, busy};
        let api = false, settings = null, selected = '', objectURL = '', serial = 0;
        const observer = new MutationObserver(() => {
            if (host.isConnected) return;
            observer.disconnect();
            key.value = '';
            if (objectURL) URL.revokeObjectURL(objectURL);
            if (active === state) active = null;
        });
        observer.observe($('main'), {childList:true});
        const current = () => host.isConnected && state === active;
        const warn = message => { if (current()) $('im-error').textContent = message; };

        function updateCounter() { $('im-count').textContent = prompt.value.length + ' / 4000'; }
        function updateKey() {
            const fromEnv = settings?.has_env && endpoint.value.trim().replace(/\/+$/, '') === settings.endpoint;
            key.required = api && !fromEnv;
            key.placeholder = fromEnv ? '留空使用本机环境变量' : '输入密钥，仅用于本次请求';
            $('im-key-note').textContent = fromEnv ? '已检测到 EVO_IMAGE_API_KEY，仅限预设地址使用。' : '不会保存密钥，提交后自动清空。';
        }
        function busy() {
            if (!current()) return;
            $('im-busy').hidden = !pending;
            submit.disabled = pending || !settings;
            submit.textContent = pending ? '正在生成…' : api ? '生成 1 张图片' : '生成模拟图';
            for (const id of ['im-demo','im-api','im-reload']) $(id).disabled = pending;
            for (const el of [key, endpoint, model, prompt]) el.readOnly = pending;
            for (const el of host.querySelectorAll('[data-idea], [data-reuse]')) el.disabled = pending;
        }
        function mode(real) {
            api = real;
            key.value = '';
            $('im-config').hidden = !api;
            $('im-demo').setAttribute('aria-pressed', String(!api));
            $('im-api').setAttribute('aria-pressed', String(api));
            endpoint.required = model.required = api;
            endpoint.disabled = model.disabled = key.disabled = !api;
            updateKey();
            $('im-note').textContent = api
                ? '真实调用可能计费。仅发送提示词、模型和生成数量，提交前请核对地址。'
                : '使用本机星空模板，按文字变化配色与星球位置。全程离线，不调用模型。';
            warn(''); busy();
        }

        function history() {
            const rows = settings?.items || [];
            $('im-items').innerHTML = rows.length ? rows.map(row => `
                <article class="im-item" data-selected="${selected === row.id}">
                    <button type="button" data-view="${esc(row.id)}" aria-pressed="${selected === row.id}">
                        <span>${label(row)} · ${esc(row.ext.toUpperCase())} · ${esc(dateTime(row.created_ms / 1000))}</span>
                        <strong>${esc(row.prompt)}</strong>
                    </button>
                    <button class="flat" type="button" data-reuse="${esc(row.id)}">复用提示词</button>
                </article>`).join('') : '<p class="im-empty">生成后可以在这里查看原图、复用提示词。最多显示最近 60 条。</p>';
            busy();
        }

        async function view(row) {
            const ticket = ++serial;
            selected = row.id;
            history(); warn('');
            if (objectURL) URL.revokeObjectURL(objectURL);
            objectURL = '';
            preview.hidden = download.hidden = true;
            preview.removeAttribute('src'); download.removeAttribute('href');
            $('im-placeholder').hidden = true;
            $('im-source').textContent = label(row);
            $('im-info').textContent = '正在读取原图…';
            try {
                const response = await fetch('/api/images/' + encodeURIComponent(row.id), {headers:{'X-Evo-Request':'1'}});
                if (!response.ok) throw Error('无法读取本机图片，请检查原文件。');
                const blob = await response.blob();
                if (!current() || ticket !== serial) return;
                objectURL = URL.createObjectURL(blob);
                preview.alt = label(row) + ' · ' + row.prompt;
                preview.src = objectURL;
                await preview.decode();
                if (!current() || ticket !== serial) return;
                preview.hidden = false;
                download.href = objectURL;
                download.download = 'EvoAgent-' + row.id + '.' + row.ext;
                download.hidden = false;
                $('im-info').textContent = `${row.model} · ${preview.naturalWidth} × ${preview.naturalHeight} · ${size(row.bytes)}`;
            } catch (error) {
                if (current() && ticket === serial) {
                    $('im-placeholder').hidden = false;
                    $('im-info').textContent = '预览失败';
                    warn(error.message);
                }
            }
        }

        async function refresh(id) {
            try {
                const data = await request('images');
                if (!current()) return;
                if (!settings) { endpoint.value = data.endpoint; model.value = data.model; }
                settings = data;
                updateKey();
                const row = data.items.find(item => item.id === (id || selected)) || data.items[0];
                if (row) await view(row); else history();
            } catch (error) { warn(error.message); }
        }
        host.addEventListener('click', e => {
            const b = e.target.closest('button');
            if (!b) return;
            if (b.id === 'im-demo' || b.id === 'im-api') return mode(b.id === 'im-api');
            if (b.id === 'im-reload') return refresh();
            if (b.dataset.idea) { prompt.value = ideas[Number(b.dataset.idea)][1]; updateCounter(); return; }
            const row = settings?.items.find(r => r.id === (b.dataset.view || b.dataset.reuse));
            if (!row) return;
            if (b.dataset.view) return view(row);
            prompt.value = row.prompt;
            updateCounter();
            prompt.focus();
        });
        endpoint.addEventListener('input', () => { key.value = ''; updateKey(); });
        prompt.addEventListener('input',updateCounter);
        $('im-form').addEventListener('submit', async e => {
            e.preventDefault(); e.stopPropagation();
            if (pending || !settings) return;
            if (!prompt.value.trim()) { warn('请先写下画面描述。'); prompt.focus(); return; }
            const body = {request_id:crypto.randomUUID(), mode:api?'api':'demo', prompt:prompt.value.trim()};
            if (api) {
                const url = endpoint.value.trim(), name = model.value.trim();
                if (!url || !name) { warn('请填写基础地址和图片模型。'); return; }
                if (!confirm(`将向 ${url} 发送提示词与密钥，使用 ${name} 生成 1 张图片。可能产生费用，确认继续？`)) return;
                Object.assign(body,{endpoint:url,model:name,key:key.value,confirm:true});
                key.value = '';
            }
            pending = true; busy(); warn('');
            try {
                const result = await request('images',body);
                await active?.refresh(result.id);
            } catch(error) {
                const message = error.message + (body.mode === 'api' ? ' 若服务已受理，请核实用量再决定是否重试。' : '');
                if (current()) warn(message); else notify(message);
            } finally {
                pending = false;
                active?.busy();
            }
        });
        updateCounter(); mode(false); refresh();
    }
})();
