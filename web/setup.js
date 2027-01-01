const form = document.getElementById('setup-form');
const input = document.getElementById('project-root');
const submit = form.querySelector('button');
const error = document.getElementById('setup-error');
const list = document.getElementById('project-list');
const displayPath = path => path.replace(/^\\\\\?\\UNC\\/i,'\\\\').replace(/^\\\\\?\\(?=[a-z]:\\)/i,'');
let current = '';
let activeRoot = null;

async function openProject(path, button) {
    if (submit.disabled) return;
    error.textContent = '';
    const caption = button.textContent;
    const buttons = [submit, ...list.querySelectorAll('button')];
    buttons.forEach(b => b.disabled = true);
    button.textContent = '正在打开…';
    try {
        const response = await fetch('/api/setup', {
            method: 'POST',
            headers: {'X-Evo-Request': '1', 'Content-Type': 'application/json'},
            body: JSON.stringify({project_root: path, current}),
        });
        if (!response.ok) throw new Error((await response.json()).error || '打开项目失败');
        location.replace('/');
    } catch (e) {
        error.textContent = e.message;
        error.scrollIntoView({block:'nearest'});
        buttons.forEach(b => b.disabled = false);
        button.textContent = caption;
    }
}

form.addEventListener('submit', event => {
    event.preventDefault();
    openProject(input.value, submit);
});

function addProject({name, root, legacy}) {
    const row = document.createElement('div');
    row.className = 'saved-project';
    const detail = document.createElement('div');
    const title = document.createElement('strong');
    title.textContent = name;
    const path = document.createElement('small');
    path.textContent = displayPath(root);
    detail.append(title, path);
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'outline';
    if (root === activeRoot) {
        row.setAttribute('aria-current','true');
        const badge = document.createElement('span');
        badge.textContent = '当前';
        title.append(badge);
        button.textContent = '返回项目';
        button.onclick = () => location.replace('/');
    } else {
        button.textContent = legacy ? '导入旧项目' : '打开';
        button.onclick = () => openProject(root, button);
    }
    row.append(detail, button);
    list.append(row);
}

async function loadProjects() {
    const response = await fetch('/api/setup', {headers:{'X-Evo-Request':'1'}});
    const data = await response.json();
    if (!response.ok) throw new Error(data.error || '无法读取项目列表');
    const {projects = [], sessions = [], warnings = []} = data;
    current = data.current || '';
    activeRoot = data.root;
    if (activeRoot) {
        document.title = '切换项目 · EvoAgent';
        document.querySelector('h1').textContent = '切换项目';
        document.querySelector('.projecthead p').textContent = '切换后，只运行所选项目的任务。';
        document.querySelector('label[for="project-root"]').textContent = '打开其他项目';
        submit.textContent = '切换项目';
    }
    if (sessions.length) {
        document.getElementById('saved-projects').hidden = false;
        sessions.sort((a,b) => Number(b.root === activeRoot) - Number(a.root === activeRoot));
        sessions.forEach(addProject);
    }
    document.getElementById('setup-notice').textContent = warnings.join('\n');
    for (const path of projects) {
        const option = document.createElement('option');
        option.value = path;
        document.getElementById('known-projects').append(option);
    }
    if (!activeRoot && projects.length === 1 && !input.value) input.value = projects[0];
    submit.disabled = false;
}

loadProjects().catch(e => { error.textContent = e.message; });
