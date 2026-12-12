(() => {
    'use strict';
    const key = 'evoagent.theme';
    const html = document.documentElement;
    const names = {light: '亮色', dark: '暗色'};
    const icons = {
        light: '<circle cx="12" cy="12" r="4"/><path d="M12 2v2m0 16v2M2 12h2m16 0h2M5 5l1.5 1.5m11 11L19 19M5 19l1.5-1.5m11-11L19 5"/>',
        dark: '<path d="M20.8 14A9 9 0 0 1 10 3.2 9 9 0 1 0 20.8 14Z"/>'
    };
    function label(mode) {
        return '<svg aria-hidden="true" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">' +
            icons[mode] + '</svg><span>' + names[mode] + '</span>';
    }
    function refresh(button) {
        const next = html.dataset.theme === 'dark' ? 'light' : 'dark';
        button.title = '切换到' + names[next] + '主题';
        button.setAttribute('aria-label', button.title);
        button.innerHTML = label(next);
    }
    function apply(value) {
        const mode = value === 'light' ? 'light' : 'dark';
        html.dataset.theme = mode;
        const meta = document.querySelector('meta[name="color-scheme"]');
        if (meta) meta.content = mode;
        document.querySelectorAll('.theme-toggle').forEach(refresh);
        document.querySelectorAll('[data-theme-choice]').forEach(button => {
            button.setAttribute('aria-pressed', String(button.dataset.themeChoice === mode));
        });
    }
    let saved;
    try { saved = localStorage.getItem(key); } catch { /* Storage may be disabled. */ }
    apply(saved);

    window.themePanel = function themePanel() {
        const buttons = ['light','dark'].map(mode =>
            '<button type="button" data-theme-choice="' + mode + '" aria-pressed="' +
            (html.dataset.theme === mode) + '">' + label(mode) + '</button>').join('');
        return '<section class="panel wide theme-panel"><div class="setting"><div><strong>界面主题</strong>' +
            '<div class="meta">仅影响当前浏览器的显示。</div></div>' +
            '<div class="theme-choices" role="group" aria-label="界面主题">' + buttons + '</div></div></section>';
    };

    function mount() {
        const host = document.querySelector('.topright') || document.querySelector('body.setup-page');
        if (!host || host.querySelector('.theme-toggle')) return;
        const button = document.createElement('button');
        button.type = 'button';
        button.className = 'theme-toggle';
        refresh(button);
        host.prepend(button);
    }
    function start() {
        mount();
        new MutationObserver(mount).observe(document.body, {childList:true, subtree:true});
    }
    if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', start, {once:true});
    else start();

    document.addEventListener('click', event => {
        const button = event.target.closest('button.theme-toggle,button[data-theme-choice]');
        if (!button) return;
        const mode = button.dataset.themeChoice || (html.dataset.theme === 'dark' ? 'light' : 'dark');
        apply(mode);
        try { localStorage.setItem(key, html.dataset.theme); } catch { /* Keep the in-page choice. */ }
    });
    window.addEventListener('storage', event => {
        if (event.key === key || event.key === null) apply(event.newValue);
    });
})();
