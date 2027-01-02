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
        '</div></div><button class="outline" data-hours>设置</button></div>';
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

// Sample separately from the project revision and leave the rest of the page
// untouched. An unavailable reading is displayed as unknown, never zero.
let sysData=null,sysReading=false,sysLast=0,sysFailure='',sysDisk='',sysHistory=[];
const diskSize=n=>!Number.isFinite(n)?'—':(n/1073741824).toFixed(1)+' GB';
const sysGlyph={
 cpu:'<rect x="5" y="5" width="14" height="14" rx="3"/><rect x="9" y="9" width="6" height="6" rx="1"/><path d="M9 2v3m6-3v3M9 19v3m6-3v3M2 9h3m-3 6h3M19 9h3m-3 6h3"/>',
 memory:'<rect x="2" y="5" width="20" height="13" rx="2"/><path d="M3 14h18M6 9v2m4-2v2m4-2v2m4-2v2M6 18v2m4-2v2m4-2v2m4-2v2"/>',
 disk:'<rect x="2" y="12" width="20" height="8" rx="3"/><path d="m2 14 3-9q.4-1 2-1h10q1.6 0 2 1l3 9M6 16h.3m3.7 0h.3"/>'
};
function sysCard(type,title,details,percent,extra=''){
    const value=Number.isFinite(percent)?Math.max(0,Math.min(100,percent)):null;
    const percentText=value===null?'—':value.toFixed(1)+'%';
    return '<div class="sys-card sys-'+type+'"><div class="sys-title"><svg class="ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round">'+sysGlyph[type]+'</svg>'+esc(title)+extra+
        '</div><div class="sys-value"><strong>'+percentText+'</strong>'+ (type==='cpu'?trend():'')+'</div><div class="sys-meter"><i style="width:'+(value??0)+'%"></i></div>'+
        '<div class="sys-detail">'+esc(details)+'</div></div>';
}
function trend(){
    if(sysHistory.length<2)return '';
    return '<svg class="sys-trend" viewBox="0 0 108 32" aria-label="CPU 近期使用率"><polyline points="'+sysHistory.map((p,i)=>(2+104*i/(sysHistory.length-1))+','+(30-p*.28)).join(' ')+'" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round" stroke-linecap="round"/></svg>';
}
function systemPanel(){
    return '<section class="panel wide" id="system-panel">'+head('run','系统运行信息','<div class="sys-actions"><span id="sys-time"></span><button class="outline" type="button" id="sys-refresh">刷新</button></div>')+'<div id="sys-cards"></div></section>';
}
function paintSystem(){
    if(!$('sys-cards'))return;
    const d=sysData,c=d?.cpu,disks=d?.disks||[];
    const disk=disks.find(v=>v.label===sysDisk)||disks[0];
    if(disk)sysDisk=disk.label;
    const fallback=d?'暂无数据':'正在读取…';
    const info=v=>v?'已用 '+diskSize(v.used)+' · 可用 '+diskSize(v.free)+' / 共 '+diskSize(v.total):fallback;
    const pct=v=>v?.total?100*v.used/v.total:null;
    const choose=disks.length>1?'<select aria-label="选择磁盘" id="sys-disk">'+disks.map(v=>'<option '+(v.label===sysDisk?'selected':'')+' value="'+esc(v.label)+'">'+esc(v.label)+(v.project?' 项目盘':'')+'</option>').join('')+'</select>':'';
    if(document.activeElement?.id!=='sys-disk')$('sys-cards').innerHTML=
        sysCard('cpu','CPU 使用率',c?.logical?c.logical+' 个逻辑处理器 · 全系统':fallback,c?.percent)+
        sysCard('memory','物理内存',info(d?.memory),pct(d?.memory))+
        sysCard('disk','存储'+(!choose&&disk?' · '+disk.label:''),info(disk),pct(disk),choose);
    $('sys-refresh').disabled=sysReading;
    $('sys-time').textContent=sysFailure?sysFailure+(d?' · 上次 '+clock(d.sampledAt):''):d?clock(d.sampledAt)+' 更新 · 每 3 秒刷新':'采样中…';
}
async function updateSystem(force=false){
    if(projectApi.changed||page!=='settings'||!$('system-panel')||document.hidden)return;
    if(sysReading||(!force&&Date.now()-sysLast<2900)){paintSystem();return;}
    sysLast=Date.now();sysReading=true;paintSystem();
    try{
        sysData=await request('system');
        if(Number.isFinite(sysData?.cpu?.percent))sysHistory=[...sysHistory.slice(-19),sysData.cpu.percent];
        sysFailure='';
    }catch{sysFailure='读取失败，请检查本机服务';}
    finally{sysReading=false;paintSystem();}
}
document.addEventListener('change',e=>{if(e.target.id==='sys-disk'){sysDisk=e.target.value;e.target.blur();paintSystem();}});

document.addEventListener('click',ev=>{
    if(ev.target.closest('#sys-refresh'))updateSystem(true);
});
