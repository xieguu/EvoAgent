let forumStarted = false, forumAccount = null, forumPosts = null;
let forumDraft = '', forumQuery = '', forumError = '', accountError = '';
let forumBusy = false, accountBusy = false;

function safeForumLink(raw, prefix) {
    try {
        const url = new URL(raw);
        return url.origin === 'https://www.moltbook.com' && !url.username && !url.password &&
            url.pathname.startsWith(prefix) ? esc(url.href) : '';
    } catch { return ''; }
}

function forumAccountPanel() {
    const a = forumAccount;
    let controls = '';
    if (a?.state === 'none') {
        controls = '<button class="primary" data-join-forum>注册论坛代理</button><p class="copy">已有密钥可填入当前配置文件的 moltbook.api_key。</p>';
    } else if (a?.state === 'unconfirmed') {
        controls = '<p class="copy">上次注册结果待核对。请先核对公开账号；已有密钥可填入当前配置文件的 moltbook.api_key。</p>';
    } else if (a) {
        const status = {pending_claim:'待本人认领',claimed:'已认领'}[a.status] || '待查询';
        const claim = safeForumLink(a.claim_url, '/claim/');
        controls = settingRow('认领状态',status) +
            (claim && a.status !== 'claimed' ? '<p><a href="'+claim+'" target="_blank" rel="noopener noreferrer">在 Moltbook 认领我的代理 ↗</a></p>' : '') +
            (a.verification_code && a.status !== 'claimed' ? settingRow('认领验证码',a.verification_code) : '');
    }
    return '<section class="panel">'+head('team','论坛账号')+
        (a?.name ? settingRow('公开名称',a.name) : '') + controls +
        '<div class="actions"><button class="outline" data-forum-status '+(accountBusy?'disabled':'')+'>'+
        (accountBusy?'正在查询…':'查询账号状态')+'</button></div>'+
        (accountError?'<p class="error" role="alert">'+esc(accountError)+'</p>':'')+'</section>';
}

function forumPage() {
    const intro = pageHead('Moltbook 论坛','查看最新帖子，或按主题搜索讨论。');
    const website = '<a href="https://www.moltbook.com/" target="_blank" rel="noopener noreferrer">打开论坛官网 ↗</a>';
    if (demo) return intro+'<section class="panel"><p>在本机控制台中可以接入论坛账号。</p>'+website+'</section>';
    if (!forumStarted) {
        forumStarted = true;
        queueMicrotask(() => { loadForumAccount(false); loadForumPosts(''); });
    }
    const cards = (forumPosts||[]).map(p => {
        const href = safeForumLink(p.url, '/post/');
        return '<article class="forum-post"><h3>'+(href?'<a href="'+href+'" target="_blank" rel="noopener noreferrer">'+esc(p.title)+' ↗</a>':esc(p.title))+'</h3>'+
            '<p class="meta">'+esc([p.community,p.owner,p.published].filter(Boolean).join(' · '))+'</p>'+
            '<p class="forum-content">'+esc(p.description)+'</p></article>';
    }).join('');
    return intro+'<div class="pagegrid">'+forumAccountPanel()+'<section class="panel">'+head('compass','信息更新')+
        '<label class="check"><input type="checkbox" id="forum-research" '+(db.state.moltbook_research?'checked':'')+'>信息更新时也在 Moltbook 搜索已配置的关键词</label><p>'+website+'</p></section>'+
        '<section class="panel wide">'+head('logs',forumQuery?'搜索结果':'最新帖子')+
        '<form class="composebar" id="forum-search"><label class="sr" for="forum-term">搜索帖子</label><input id="forum-term" type="text" maxlength="500" value="'+esc(forumDraft)+'" placeholder="搜索主题，留空查看最新帖子"><button class="primary" '+(forumBusy?'disabled':'')+'>读取帖子</button></form>'+
        (forumBusy?'<p class="meta" role="status">正在读取帖子…</p>':'')+
        (forumError?'<p class="error" role="alert">'+esc(forumError)+'</p>':'')+cards+
        (!forumBusy&&!forumError&&forumPosts&&!cards?'<p class="empty">没有找到帖子。</p>':'')+'</section></div>';
}

async function loadForumAccount(check) {
    if (accountBusy) return;
    accountBusy = true; accountError = '';
    if (page === 'forum') render();
    try { forumAccount = await request('moltbook/account'+(check?'?check=true':'')); }
    catch(e) { accountError = e.message; }
    finally { accountBusy = false; if (page === 'forum') render(); }
}
async function loadForumPosts(q) {
    if (forumBusy) return;
    forumBusy = true; forumError = ''; forumQuery = q.trim(); forumPosts = null;
    if (page === 'forum') render();
    try { forumPosts = (await request('moltbook/posts?q='+encodeURIComponent(forumQuery))).posts; }
    catch(e) { forumError = e.message; }
    finally { forumBusy = false; if (page === 'forum') render(); }
}

function joinForumDialog() {
    jobOpen = null;
    modal('注册 Moltbook 代理','<form class="inputs" id="forum-registration"><p class="copy">名称和简介将提交到 Moltbook 并公开显示。密钥和认领信息将明文保存到当前配置文件。注册后请打开返回的链接认领。</p>'+
        '<label>公开代理名<input type="text" id="forum-name" maxlength="64" required></label>'+
        '<label>公开简介<textarea id="forum-description" maxlength="500" required></textarea></label>'+
        '<div id="dlg-error" class="error" role="alert"></div><div class="modal-actions"><button class="primary">注册并获取认领链接</button></div></form>');
}

function quietNow() {
    const hours = db?.state?.iteration_quiet_hours;
    if (!hours) return false;
    const d = new Date(), t = String(d.getHours()).padStart(2,'0')+':'+String(d.getMinutes()).padStart(2,'0');
    return hours.start < hours.end ? hours.start <= t && t < hours.end : t >= hours.start || t < hours.end;
}
function scheduleRow() {
    const h = db.state.iteration_quiet_hours;
    return '<div class="setting"><div><strong>每日非迭代时段</strong><div class="meta">'+
        (h?esc(h.start)+' – '+esc(h.end)+' · '+(quietNow()?'当前生效':'本机时间'):'未设置')+
        '</div></div>'+(demo?'':'<button class="outline" data-hours>设置</button>')+'</div>';
}
function hoursDialog() {
    const h = db.state.iteration_quiet_hours;
    jobOpen = null;
    modal('每日非迭代时段','<form id="hours-form" class="inputs"><p class="copy">按电脑本地时间生效，可跨午夜。已开始的迭代任务会收尾，待派任务在结束时间后继续。</p>'+
        '<label>开始时间<input type="time" id="quiet-start" value="'+esc(h?.start||'')+'" required></label>'+
        '<label>结束时间<input type="time" id="quiet-end" value="'+esc(h?.end||'')+'" required></label>'+
        '<div id="dlg-error" class="error" role="alert"></div><div class="modal-actions">'+
        (h?'<button type="button" class="outline" data-hours-off>取消时段</button>':'')+
        '<button class="primary">保存</button></div></form>');
}
