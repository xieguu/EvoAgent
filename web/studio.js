// Local planning and delivery, rendered from the server's versioned run history.
const renderStudio=(()=>{
    const samples=[
        ['深空漫游',25], ['月球茶歇',5], ['沉浸写作',45]
    ];
    const example=([name,n])=>`做一个名为「${name}」的 ${n} 分钟专注计时器，支持暂停、重置和主题切换`;
    const actors=[{id:'codex',name:'Codex'},{id:'claude',name:'Claude'},{id:'agy',name:'agy'}];
    const status={draft:'待确认',pending:'等待依赖',queued:'排队中',running:'执行中',verifying:'验收中',
        repairing:'返工中',done:'已完成',failed:'失败',blocked:'已阻塞',cancelled:'已取消',interrupted:'已中断'};
    const checks={diff:'仅检查补丁',cargo:'cargo test --locked --offline',node:'node --test'};
    const active=r=>['running','verifying','repairing'].includes(r.status);
    const mayRework=r=>!r.demo&&r.edit&&r.status==='failed';
    const recheckOnly=r=>mayRework(r)&&r.tasks.every(t=>t.status==='done');
    const runs=()=>db.state.studio||[];
    const chooseRun=()=>runs().find(r=>r.id===runId);
    const people=()=>db.state.team.filter(m=>db.available?.includes(m.id));
    const canEdit=()=>['ask','worktree'].includes(db.settings?.policy?.permission);
    const canEditApi=()=>canEdit()&&db.settings?.policy?.curlWrite===true;
    const writable=m=>m.engine==='Api'?canEditApi():canEdit()&&['Codex','Claude','Agy'].includes(m.engine);
    const writeAllowed=()=>people().some(writable);
    const options=(r,t)=>r.demo?actors:people().filter(m=>!t.write||writable(m));
    const access=(r,t)=>r.demo?'模拟':t.write?'隔离编辑':
        (taskJobs(t).at(-1)?.actor||getMember(t.member_id)?.engine)==='Api'?'仅文本':'只读';
    const name=(r,t)=>r.demo?actors.find(m=>m.id===t.member_id)?.name:
        db.state.jobs.find(j=>j.id===t.jobs?.at(-1))?.addressed_as||getMember(t.member_id)?.name||t.member_id;
    const taskJobs=t=>t.jobs?.map(id=>db.state.jobs.find(j=>j.id===id)).filter(Boolean)||[];
    const stateBadge=(v,s=status[v])=>`<span class="st-status" data-state="${esc(v)}"><i></i>${esc(s||v)}</span>`;
    const btn=(key,txt,style='outline',dis=false)=>`<button type="button" data-studio="${key}" class="${style}"${dis||busy?' disabled':''}>${txt}</button>`;
    const opt=(val,txt,current)=>`<option value="${esc(val)}"${String(val)===String(current)?' selected':''}>${esc(txt)}</option>`;
    function warning(r,checkOnly=false){
        if(r.demo||!r.edit)return '';
        const writers=new Set(r.tasks?taskList(r).filter(t=>t.write).map(t=>getMember(t.member_id))
            .filter(m=>m?.engine==='Api').map(m=>mention(m.name)):[]);
        const api=writers.size?`${[...writers].join('、')} 可将工作树中的文本发送给所选 API 服务，并可能多次调用和计费。`:'';
        const test=r.check==='diff'?'':`将在候选目录执行 ${checks[r.check]}。测试可运行项目代码并访问本机，仅限可信项目。`;
        return (checkOnly?'':api)+test;
    }
    const form={demo:true,sample:example(samples[0]),goal:'',repair_demo:true,edit:false,check:'diff'};
    // Only keep a client-side edit buffer for a draft. Its original version travels
    // back with edits, so another tab cannot unknowingly overwrite newer changes.
    let runId, selected, buffer, rework, dirty=false, busy=false, failure='', paintKey='';
    const goalText=()=>form.demo?form.sample:form.goal;
    const here=()=>$('studio')&&page==='studio';
    // Keep the example preview in sync with simulator::requested, including
    // full-width digits and quotation marks copied from a Chinese input method.
    function sampleInfo(){
        const text=form.sample.replace(/[０-９]/g,c=>String.fromCharCode(c.charCodeAt(0)-0xfee0));
        const duration=text.match(/(-?\d+(?:\.\d+)?)\s*分钟/)||text.match(/(-?\d+(?:\.\d+)?)\s*(?:分鐘|min)/i);
        const quotes=['「」','『』','“”','""','《》'];
        let title='';
        for(const [start,end] of quotes){
            const i=form.sample.indexOf(start),j=form.sample.indexOf(end,i+1);
            if(i<0||j<0)continue;
            title=form.sample.slice(i+1,j).trim();
            if(title)break;
        }
        const minutes=duration?Number(duration[1]):25;
        return {title:[...(title||samples[0][0])].slice(0,36).join(''),minutes:duration?.[1].includes('.')?NaN:minutes};
    }

    function clockArt(){
        const marks=Array.from({length:60},(_,i)=>`<path transform="rotate(${i*6} 160 150)" d="M160 44v${i%5?3:8}" opacity="${i%5 ? 0.35 : 1}"/>`).join('');
        return `<div class="st-orbit" aria-hidden="true">
            <svg viewBox="0 0 320 300" fill="none">
                <defs><linearGradient id="st-spectrum" x1="0" y1="0" x2="1" y2="1">
                    <stop stop-color="#46e2cc"/><stop offset=".5" stop-color="#69b7ff"/><stop offset="1" stop-color="#b799ff"/>
                </linearGradient></defs>
                <g stroke="#c1cfff" stroke-opacity=".3"><circle cx="160" cy="150" r="123" stroke-dasharray="1 6"/>
                    <ellipse rx="173" ry="48" transform="translate(160 150) rotate(-31)"/>
                    <ellipse rx="179" ry="50" transform="translate(160 150) rotate(-33)"/>
                </g>
                <circle cx="23" cy="242" r="5" fill="#97cdfb"/><circle cx="289" cy="55" r="3" fill="#e4d3ff"/>
                <circle cx="94" cy="46" r="2.6" fill="#f8f1ff"/>
                <circle cx="160" cy="150" r="109" fill="#151e4e" fill-opacity=".84"/>
                <g stroke="#bed4ff" stroke-width="1.5">${marks}</g>
                <circle cx="160" cy="150" r="90" stroke="#acbbff" stroke-opacity=".16" stroke-width="5"/>
                <circle cx="160" cy="150" r="90" stroke="url(#st-spectrum)" stroke-width="5" stroke-linecap="round"
                    stroke-dasharray="428 566" transform="rotate(-90 160 150)"/>
                <circle cx="160" cy="60" r="4" fill="white"/>
            </svg>
            <div><span id="st-clock-title"></span><strong id="st-clock"></strong><small>专注计时器</small></div>
        </div>`;
    }

    function updateClock(){
        const {title,minutes}=sampleInfo();
        const valid=Number.isInteger(minutes)&&minutes>=1&&minutes<=180;
        $('st-clock-title').textContent=title;
        $('st-clock').textContent=valid?String(minutes).padStart(2,'0')+':00':'—';
        $('st-goal').setCustomValidity(valid?'':'请输入 1 至 180 之间的整数分钟数');
        document.querySelectorAll('[data-st-sample]').forEach(b=>b.setAttribute('aria-pressed',String(form.sample===example(samples[b.dataset.stSample]))));
    }

    function modeButtons(){
        if(studioSandbox)return `<span class="st-tag">${ico('team')}模拟团队</span>`;
        return `<div class="st-tabs" role="group" aria-label="选择执行环境">
            <button data-studio="demo" aria-pressed="${form.demo}">${ico('rocket')}离线模拟</button>
            <button data-studio="real" aria-pressed="${!form.demo}">${ico('control')}真实项目</button>
        </div>`;
    }

    function roster(){
        const members=db.state.team;
        return `<aside class="st-roster"><h3>${ico('team')}本机成员 <span>${people().length} / ${members.length} 可选</span></h3>
            <div>${members.map(m=>`<div class="st-person">
                <b>${esc(mention(m.name))}</b><span>${esc(label[m.engine])}</span>
                <small>${db.available?.includes(m.id)?writable(m)?'可编辑':m.engine==='Api'?'仅文本':'只读':'待配置'}</small>
            </div>`).join('')}</div>
            <p>这里只检查本机配置。只读 API 成员仅接收任务和前序结果，不能读取文件。</p>
            ${members.some(m=>m.engine==='Api')&&!canEditApi()?'<p>要让 API 修改文件，请在「系统设置 → 会话与权限 → 编辑设置」允许编辑，并开启「允许 API（curl）通过本地代理编辑独立工作树」。</p>':''}
            ${go('settings','配置成员 ↗')}${go('tests','模型测试 ↗')}</aside>`;
    }

    function startForm(){
        const sim=form.demo;
        const edit=!sim&&form.edit&&writeAllowed();
        const check=edit?form.check:'diff';
        const samplesHtml=samples.map(([n,m],i)=>`<button data-st-sample="${i}">${n} · ${m} 分</button>`).join('');
        const guide=sim?
            [['team','确认分工','自由分配模拟的 Codex、Claude 和 agy。'],
             ['flow','并行制作','界面和计时配置同时生成，汇合后交给审查成员。'],
             ['download','验收与下载','本机校验时长和页面，下载 HTML 后双击打开。']]:
            [['team','本地生成计划','按成员可用性分工，运行前可调整指令和依赖。'],
             ['flow','按依赖执行',edit?'在独立 Git 工作树修改代码，汇集为候选版本。':'不授权写入。成员按顺序交接结果，独立节点可并行。'],
             ['logs','核对结果',edit?'核对补丁和验收报告，自行决定是否合并。':'查看实际回复、调用记录与未完成项。']];
        return `<section class="st-launch panel">
            <div class="st-prompt">
                ${modeButtons()}
                <h2><label for="st-goal">${sim?'一起做个专注计时器':'你想让团队完成什么？'}</label></h2>
                <p>${sim?'离线模板仅支持计时器，无需密钥。可修改「标题」和时长（1–180 分钟）。':'计划由本地模板生成，确认执行后才会调用真实工具，可能产生费用。'}</p>
                <textarea id="st-goal" maxlength="4000" rows="3" required placeholder="描述目标、限制和验收标准，例如检查项目启动流程并汇总风险。">${esc(goalText())}</textarea>
                ${sim?`<div class="st-samples">${samplesHtml}</div>`:`
                    <div class="st-permit">
                        <label><input type="checkbox" id="st-edit"${edit?' checked':''}${writeAllowed()?'':' disabled'}>允许成员在独立工作树编辑</label>
                        ${edit?`<select id="st-check" aria-label="验收方式">${Object.entries(checks).map(([k,v])=>opt(k,v,check)).join('')}</select>`:''}
                    </div>
                    <p>${writeAllowed()?edit?'需要有提交记录的 Git 项目，不会自动合并到主目录。':'当前只读，不允许成员写入项目。':
                        db.settings?.policy?.permission==='read'?'系统设置已限制为只读。':'请先配置命令行成员或启用 API 编辑权限。'}</p>
                    ${check!=='diff'?`<p class="st-risk">${esc(warning({edit,check}))}</p>`:''}`}
                <div class="st-submit">
                    ${sim?`<label><input type="checkbox" id="st-repair" ${form.repair_demo?'checked':''}>演示自动返工
                        <small>首次故意写错时长，验收后修正一次。</small></label>`:
                        `<span>当前项目 · ${esc(db.project)}</span>`}
                    ${btn('plan','生成计划 '+ico('send'),'primary',!sim&&!people().length)}
                </div>
            </div>
            ${sim?clockArt():roster()}
        </section>
        <div class="st-guide">${guide.map(([ic,title,tip],i)=>`<div><span>${ico(ic)}</span><div>
            <strong>${i+1}. ${title}</strong><p>${tip}</p></div></div>`).join('')}</div>`;
    }

    function makeBuffer(r){
        const tasks=r.tasks.map(({id,instruction,member_id,depends_on})=>({id,instruction,member_id,depends_on:[...depends_on]}));
        return {id:r.id,version:r.version,tasks};
    }
    function taskList(r){
        if(r.status!=='draft')return r.tasks;
        if(!buffer||buffer.id!==r.id||(!dirty&&buffer.version!==r.version))buffer=makeBuffer(r);
        return r.tasks.map(t=>({...t,...buffer.tasks.find(v=>v.id===t.id)}));
    }

    // Render the dependency graph in topological columns. Dependency labels stay
    // visible on mobile, where a vertical list replaces the edge overlay.
    function layers(tasks){
        const done=new Set(),groups=[];
        while(done.size<tasks.length){
            const next=tasks.filter(t=>!done.has(t.id)&&t.depends_on.every(id=>done.has(id)));
            if(!next.length)return null;
            groups.push(next);
            for(const t of next)done.add(t.id);
        }
        return groups;
    }
    function graph(r,tasks,columns,current){
        const draft=r.status==='draft';
        const cards=(columns||[tasks]).map((group,i)=>`<div class="st-column"><span class="st-phase">${columns?'阶段 '+(i+1):'检查依赖'}${columns&&new Set(group.map(t=>t.member_id)).size>1?' · 可并行':''}</span>
            <div>${group.map(t=>`<button type="button" class="st-node" data-state="${esc(t.status)}" data-st-task="${esc(t.id)}" aria-pressed="${current===t.id}">
                <span class="st-node-top"><small>${String(tasks.indexOf(t)+1).padStart(2,'0')}</small>
                    ${draft?`<small>${access(r,t)}</small>`:stateBadge(t.status)}</span>
                <strong>${esc(t.title)}</strong><span class="st-assignee">${ico('team')}${esc(name(r,t))}${t.jobs?.length>1?' · 第 '+t.jobs.length+' 次':''}</span>
                <span class="st-upstream">${t.depends_on.length?'依赖 '+t.depends_on.map(id=>tasks.findIndex(x=>x.id===id)+1).join('、'):'无依赖'}</span>
            </button>`).join('')}</div>
        </div>`).join('');
        return `<div class="st-graph"><div id="st-map">
            <svg id="st-edges" xmlns="http://www.w3.org/2000/svg" aria-hidden="true"></svg>${cards}
        </div></div>`;
    }

    function drawEdges(tasks){
        const board=$('st-map');
        if(!board)return;
        const nodes=new Map([...board.querySelectorAll('[data-st-task]')].map(el=>[el.dataset.stTask,el]));
        const bounds=board.getBoundingClientRect();
        const edges=[];
        for(const t of tasks){
            const target=nodes.get(t.id).getBoundingClientRect();
            for(const dep of t.depends_on){
                const from=nodes.get(dep)?.getBoundingClientRect();
                if(!from||from.right>=target.left)continue;
                const x1=from.right-bounds.left,x2=target.left-bounds.left;
                const y1=from.top+from.height/2-bounds.top,y2=target.top+target.height/2-bounds.top;
                const mid=(x1+x2)/2;
                edges.push(`<path d="M${x1} ${y1} C${mid} ${y1} ${mid} ${y2} ${x2} ${y2}"/>`);
            }
        }
        $('st-edges').innerHTML=edges.join('');
    }

    function editor(r,t,tasks){
        const choices=options(r,t);
        const invalid=!choices.some(m=>m.id===t.member_id);
        return `<div class="st-editor">
            <h3>${esc(t.title)}</h3>
            <label for="st-member">执行成员 · ${access(r,t)}</label>
            <select id="st-member">${invalid?opt(t.member_id,'请重新选择成员',t.member_id):''}
                ${choices.map(m=>opt(m.id,r.demo?m.name:`${mention(m.name)} · ${label[m.engine]}`,t.member_id)).join('')}</select>
            <label for="st-instruction">任务指令</label>
            <textarea rows="4" id="st-instruction" required maxlength="3000">${esc(t.instruction)}</textarea>
            ${tasks.length>1?`<fieldset><legend>等待哪些任务完成${r.demo?'（模板固定）':''}</legend>
                ${tasks.filter(x=>x!==t).map(x=>`<label>
                    <input type="checkbox" data-st-dep="${esc(x.id)}"${t.depends_on.includes(x.id)?' checked':''}${r.demo?' disabled':''}>${esc(x.title)}</label>`).join('')}
            </fieldset>`:''}
            ${r.demo?'<p>模拟成员按固定模板产出文件，指令用于记录分工。</p>':''}
        </div>`;
    }

    function details(r,t,tasks){
        const jobs=taskJobs(t);
        const upstream=t.depends_on.map(id=>tasks.find(v=>v.id===id)?.title).join('、');
        return `<div class="st-detail">
            <h3>${esc(t.title)}</h3>
            <p>${esc(name(r,t))} · ${access(r,t)}${upstream?' · 依赖 '+esc(upstream):''}</p>
            <details ${jobs.length?'':'open'}><summary>任务指令</summary><pre>${esc(t.instruction)}</pre></details>
            ${jobs.slice().reverse().map((j,i)=>`<details${i?'':' open'}>
                <summary>第 ${jobs.length-i} 次 · #${j.id} · ${esc(status[j.status]||j.status)}</summary>
                <p>${clock(j.started)} – ${clock(j.ended)}${j.exit_code!=null?' · 退出码 '+esc(j.exit_code):''}</p>
                ${j.error?`<pre class="st-risk">${esc(j.error)}</pre>`:''}
                ${j.output?`<pre>${esc(j.output)}</pre>`:''}
                ${j.changes?`<pre>${esc(j.changes)}</pre>`:''}
                ${j.workspace?`<p>${esc(j.workspace)}</p>`:''}
                ${!studioSandbox?`<button type="button" class="flat" data-job="${j.id}">查看执行日志 ↗</button>`:''}
            </details>`).join('')}
        </div>`;
    }
    function reworkForm(r){
        if(!mayRework(r))return '';
        const writers=r.tasks.filter(t=>t.write);
        if(!writers.length)return '';
        if(rework?.id!==r.id){
            const task=writers.find(t=>t.status==='failed')||writers[0];
            rework={id:r.id,task_id:task.id,feedback:''};
        }
        return `<section class="st-rework">
            <h3>指定返工</h3>
            <p>保留已完成的独立分支，重跑所选任务、依赖它的任务和失败任务。上次失败摘要可能包含测试输出，会发送给所选服务，可能产生费用。</p>
            <div>
                <label>退回给
                    <select id="st-rework-task">${writers.map(t=>opt(t.id,t.title+' · '+name(r,t),rework.task_id)).join('')}</select>
                </label>
                <label>返工说明（选填）
                    <textarea id="st-feedback" rows="2" maxlength="1200" placeholder="说明需要修正的内容，最多 1200 字。">${esc(rework.feedback)}</textarea>
                </label>
                ${btn('rework',ico('cycle')+' 退回修改')}
            </div>
        </section>`;
    }
    function report(r){
        if(!r.demo&&!r.edit&&r.status==='done'){
            const output=taskJobs(r.tasks.at(-1)).at(-1)?.output;
            if(output)return `<section class="st-report panel">
                <h3>${ico('logs')}最终答复</h3><pre>${esc(output)}</pre>
                ${r.report?`<p>${esc(r.report)}</p>`:''}
            </section>`;
        }
        if(!r.artifact&&!r.report&&!r.error&&!mayRework(r))return '';
        return `<section class="st-report panel">
            <div><h3>${ico('logs')}${r.artifact?'验收与交付':'验收记录'}</h3>
                ${r.artifact?`<span>${esc(r.artifact)} · ${r.demo?'下载后用浏览器打开':'应用前请检查补丁和本机改动'}</span>`:''}
                ${r.artifact?btn('download',ico('download')+(r.demo?' 下载 HTML':' 下载补丁'),'primary'):''}
            </div>
            ${r.error?`<pre class="st-risk" role="alert">${esc(r.error)}</pre>`:''}
            ${r.report?`<pre>${esc(r.report)}</pre>`:''}
            ${reworkForm(r)}
        </section>`;
    }
    function runView(r){
        const draft=r.status==='draft';
        const tasks=taskList(r);
        const columns=layers(tasks);
        const chosen=tasks.find(t=>t.id===selected)||tasks.find(t=>t.status==='failed')||tasks.find(t=>t.status==='running')||tasks.at(r.status==='done'?-1:0);
        if(draft)selected=chosen.id;
        const complete=tasks.filter(t=>t.status==='done').length;
        let problem='';
        if(draft){
            if(buffer.version!==r.version)problem='计划已在其他窗口更新，请重新载入后再修改。';
            else if(!columns)problem='任务之间存在循环或无效依赖，请取消相应勾选。';
            else if(!r.demo&&r.edit&&!writeAllowed())problem='工作树编辑权限不可用，请检查「系统设置 → 会话与权限」。';
            else if(tasks.some(t=>!options(r,t).some(m=>m.id===t.member_id)))problem='有任务缺少可用成员，请重新分配。API 编辑还需在「系统设置 → 会话与权限」单独开启。';
        }
        const retry=['failed','interrupted'].includes(r.status);
        const intro=r.demo?'模拟 CLI · 仅写入演示目录'+(r.repair_demo?' · 演示自动返工':''):
            `${r.edit?'独立工作树 · '+checks[r.check]:'只读'} · ${db.project}`;
        return `<section class="st-run panel">
            <div class="st-runhead">
                <div role="status">${stateBadge(r.status)}<span>${esc(intro)}</span></div>
                <div class="st-action">
                    ${draft?btn('save','保存计划','outline',!!problem)+btn('start',ico('play')+(r.demo?' 开始模拟':' 确认执行'),'primary',!!problem):''}
                    ${active(r)?btn('cancel',ico('stop')+' 取消任务','stop'):''}
                    ${retry?btn('retry',ico('cycle')+(recheckOnly(r)?' 重新验收':' 重试'),'outline'):''}
                </div>
            </div>
            <h2>${esc(r.goal)}</h2>
            <p>${draft?'选择任务卡，调整分工后再执行。':`已完成 ${complete} / ${tasks.length} 项 · ${dateTime(r.created)}`}
                ${r.base?' · 基线 '+esc(r.base.slice(0,10)):''}${!r.demo&&(draft||retry)&&!recheckOnly(r)?' · 将调用真实成员，可能产生费用。':''}</p>
            ${!r.demo&&(draft||retry)&&warning(r,recheckOnly(r))?`<p class="st-risk">${esc(warning(r,recheckOnly(r)))}</p>`:''}
            ${problem?`<p class="st-risk" role="alert">${problem}${buffer.version!==r.version?btn('reload','重新载入','flat'):''}</p>`:''}
            ${!studioSandbox&&db.state.mode!=='ready'&&(draft||active(r))?`<p class="st-risk">调度器${esc(label[db.state.mode])}，恢复后才能继续。${go('control','前往运行控制 ↗')}</p>`:''}
        </section>
        ${report(r)}
        <section class="st-board panel">
            ${graph(r,tasks,columns,chosen.id)}
            <aside id="st-inspector">${draft?editor(r,chosen,tasks):details(r,chosen,tasks)}</aside>
        </section>`;
    }

    let observer;
    function render(force=false){
        if(page!=='studio'||!db)return;
        if(runId===undefined)runId=runs().at(-1)?.id||null;
        const r=chooseRun();
        const key=JSON.stringify([runId,r,r?.tasks.map(taskJobs),runs().map(x=>[x.id,x.status]),db.available,
            db.state.team.map(m=>[m.id,m.name,m.engine]),db.state.mode,db.settings?.policy?.permission,db.settings?.policy?.curlWrite]);
        if(!force&&here()&&paintKey===key)return;
        const el=document.activeElement;
        const focus=el?.closest('#studio')&&el.id;
        const cursor=el?.tagName==='TEXTAREA'?[el.selectionStart,el.selectionEnd]:null;
        const scroll=$('st-map')?.parentElement.scrollLeft||0;
        const history=runs().length?`<select id="st-history" aria-label="任务历史">
            ${opt('','任务历史 · '+runs().length,runId??'')}
            ${runs().slice().reverse().map(x=>opt(x.id,`#${x.id} · ${x.demo?'模拟':'真实'} · ${status[x.status]} · ${x.goal.slice(0,36)}`,runId)).join('')}
        </select>`:'';
        $('main').innerHTML=`<div id="studio">
            <div class="st-top">
                <h1>${r?'任务 #'+r.id:'新建任务'}</h1>
                <div>${history}${r?btn('new','＋ 新任务'):''}</div>
            </div>
            <div id="st-failure" class="st-risk" role="alert">${esc(failure)}</div>
            ${r?runView(r):startForm()}
        </div>`;
        paintKey=key;
        observer?.disconnect();
        if(r){
            const tasks=taskList(r);
            observer=new ResizeObserver(()=>drawEdges(tasks));
            observer.observe($('st-map'));
            $('st-map').parentElement.scrollLeft=scroll;
        }else if(form.demo)updateClock();
        if(focus&&$(focus)){
            $(focus).focus({preventScroll:true});
            if(cursor)$(focus).setSelectionRange(...cursor);
        }
    }

    function selectRun(id){
        if(dirty&&!confirm('当前计划有未保存的调整，离开会放弃这些调整。继续吗？'))return render(true);
        runId=id;
        selected=buffer=rework=null;
        dirty=false;failure='';
        render(true);
        window.scrollTo(0,0);
    }
    function editTask(change){
        const t=buffer?.tasks.find(x=>x.id===selected);
        if(!t)return;
        change(t);
        dirty=true;
    }

    async function download(r){
        const res=await fetch(`${apiRoot}studio/${r.id}/download`,{headers:{'X-Evo-Request':'1'}});
        if(!res.ok)throw Error((await res.json()).error||'无法读取交付文件');
        const url=URL.createObjectURL(await res.blob());
        const a=document.createElement('a');
        a.href=url;a.download=r.artifact;a.click();
        setTimeout(()=>URL.revokeObjectURL(url),60000);
    }
    async function submit(op){
        if(busy)return;
        const r=chooseRun();
        let body={op,id:r?.id};
        if(op==='plan'){
            if(!$('st-goal').reportValidity())return;
            const goal=goalText().trim();
            if(!goal)throw Error('请输入任务目标');
            const edit=!form.demo&&form.edit&&writeAllowed();
            body={op,goal,edit,demo:form.demo,repair_demo:form.demo&&form.repair_demo,check:edit?form.check:'diff'};
        }else if(op==='start'||op==='save'){
            if(!buffer||buffer.id!==r.id)return;
            if(buffer.tasks.some(t=>!t.instruction.trim()))throw Error('每个任务都要填写执行指令');
            body={op,...buffer};
        }else if(op==='rework'){
            if(!mayRework(r)||rework?.id!==r.id)return;
            const task=r.tasks.find(t=>t.write&&t.id===rework.task_id);
            if(!task)throw Error('请选择需要返工的编辑任务');
            if(!confirm(`确认将「${task.title}」退回给 ${name(r,task)}？上次失败摘要可能包含测试输出，会连同返工说明发给所选服务，可能产生费用。${warning(r)}`))return;
            body={op,id:r.id,task_id:task.id,feedback:rework.feedback.trim()};
        }
        if(op==='cancel'&&!confirm('取消未完成的任务？已产生的记录和文件将保留。'))return;
        if(!r?.demo&&(op==='start'||op==='retry')){
            const message=op==='retry'&&recheckOnly(r)?
                `将重新验收已有改动。${warning(r,true)}确认重新验收？`:
                `将向真实成员发送任务和项目上下文，可能产生费用。请确保成员服务可信。${warning(r)}确认${op==='start'?'开始':'重试'}？`;
            if(!confirm(message))return;
        }
        failure='';busy=true;
        $('studio').inert=true;
        try{
            if(op==='download')return await download(r);
            const result=await request('studio',body);
            if(op==='plan'){runId=result.id;form.edit=false;form.check='diff';}
            if(op==='save')notify('计划已保存');
            selected=op==='save'?selected:null;
            buffer=rework=null;dirty=false;
            await refresh(true);
        }finally{
            busy=false;
            render(true);
        }
    }

    document.addEventListener('input',e=>{
        if(!here()||busy)return;
        const el=e.target;
        if(el.id==='st-goal'){
            if(form.demo){form.sample=el.value;updateClock();}
            else form.goal=el.value;
        }else if(el.id==='st-instruction')editTask(t=>t.instruction=el.value);
        else if(el.id==='st-feedback'&&rework)rework.feedback=el.value;
    });
    document.addEventListener('change',e=>{
        if(!here()||busy)return;
        const el=e.target;
        if(el.id==='st-history')return selectRun(Number(el.value)||null);
        if(el.id==='st-rework-task'&&rework){rework.task_id=el.value;return;}
        if(el.id==='st-member')editTask(t=>t.member_id=el.value);
        else if(el.hasAttribute('data-st-dep'))editTask(t=>{
            const id=el.dataset.stDep;
            t.depends_on=el.checked?[...t.depends_on,id]:t.depends_on.filter(v=>v!==id);
        });
        else if(el.id==='st-repair'){form.repair_demo=el.checked;return;}
        else if(el.id==='st-edit')form.edit=el.checked;
        else if(el.id==='st-check')form.check=el.value;
        else return;
        render(true);
    });
    document.addEventListener('click',async e=>{
        const target=e.target.closest('button[data-st-run]');
        if(target&&!busy){
            dismiss();
            if(page!=='studio')navigate('studio');
            if(Number(target.dataset.stRun)!==runId)selectRun(Number(target.dataset.stRun));
            return;
        }
        if(!here()||busy)return;
        const b=e.target.closest('#studio button');
        if(!b)return;
        if(b.hasAttribute('data-st-task')){
            selected=b.dataset.stTask;
            render(true);
            const node=[...document.querySelectorAll('[data-st-task]')].find(n=>n.dataset.stTask===selected);
            node?.focus({preventScroll:true});
            if($('st-inspector').getBoundingClientRect().top>window.innerHeight-130)$('st-inspector').scrollIntoView({block:'nearest'});
            return;
        }
        if(b.hasAttribute('data-st-sample')){form.sample=example(samples[b.dataset.stSample]);return render(true);}
        const op=b.dataset.studio;
        if(!op)return;
        if(op==='new')return selectRun(null);
        if(op==='reload'){buffer=null;dirty=false;return render(true);}
        if(op==='real'||op==='demo'){
            form.demo=studioSandbox||op==='demo';failure='';return render(true);
        }
        try{await submit(op);}
        catch(e){
            failure=e.message;
            if(here()){$('st-failure').textContent=failure;$('st-failure').scrollIntoView({block:'nearest'});}
            else notify(failure);
        }
    });
    window.addEventListener('beforeunload',e=>{if(dirty){e.preventDefault();e.returnValue=true;}});
    return render;
})();
