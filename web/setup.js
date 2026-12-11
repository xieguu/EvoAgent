const form = document.getElementById('setup-form');
form.addEventListener('submit', async event => {
    event.preventDefault();
    const button = form.querySelector('button');
    if (button.disabled) return;
    const error = document.getElementById('setup-error');
    error.textContent = '';
    button.disabled = true;
    button.textContent = '正在打开项目…';
    try {
        const response = await fetch('/api/setup', {
            method: 'POST',
            headers: {'X-Evo-Request': '1', 'Content-Type': 'application/json'},
            body: JSON.stringify({project_root: document.getElementById('project-root').value}),
        });
        if (!response.ok) throw new Error((await response.json()).error || '启动项目失败');
        location.replace('/');
    } catch (e) {
        error.textContent = e.message;
        button.disabled = false;
        button.textContent = '进入控制台';
    }
});

// Only preselect a unique existing trusted folder. A user can always choose another.
fetch('/api/setup',{headers:{'X-Evo-Request':'1'}}).then(r=>r.ok?r.json():{}).then(({projects=[]})=>{
    const input=document.getElementById('project-root');
    for(const path of projects){const option=document.createElement('option');option.value=path;document.getElementById('known-projects').append(option);}
    if(projects.length===1&&!input.value)input.value=projects[0];
}).catch(()=>{});
