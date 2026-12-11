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
