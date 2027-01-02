// Each console page stays bound to the project from its first state response.
// The setup page sends its own "current" value when switching projects.
function createApi({sandbox = false, onProjectChange} = {}) {
    const prefix = sandbox ? '/api/demo/' : '/api/';
    const changedMessage = '项目已切换，请刷新后操作';
    let token = '', changed = false, latestState = 0;

    function stop() {
        if (!changed) {
            changed = true;
            onProjectChange?.();
        }
        throw new Error(changedMessage);
    }

    async function failure(response) {
        const status = response.status;
        const type = response.headers.get('Content-Type') || '';
        if (type.includes('application/json')) {
            const problem = await response.json();
            if (status === 409 && problem.project_changed) stop();
            if (problem.error) throw new Error(problem.error);
        }
        if (status === 413) throw new Error('提交内容过大，请缩短后重试（HTTP 413）');
        if (status === 422) throw new Error('提交的数据格式不正确，请检查输入（HTTP 422）');
        throw new Error('本机服务请求失败（HTTP ' + status + '）');
    }

    async function send(route, payload, binary) {
        if (changed) stop();
        const resource = route.split('?')[0];
        const stateRead = resource === 'state';
        const sequence = stateRead ? ++latestState : 0;
        if (!sandbox && !token && !stateRead && resource !== 'setup') {
            throw new Error('请等待当前项目加载完成');
        }
        const headers = {'X-Evo-Request': '1'};
        if (token) headers['X-Evo-Project'] = token;
        const options = {headers};
        if (payload !== undefined) {
            options.method = 'POST';
            headers['Content-Type'] = 'application/json';
            options.body = JSON.stringify(payload);
        }
        const response = await fetch(prefix + route, options);
        if (changed) stop();
        if (!response.ok) return failure(response);
        if (response.status === 204) return null;
        const result = binary ? await response.blob() : await response.json();
        if (changed) stop();
        if (stateRead && sequence !== latestState) return null;
        if (stateRead && !sandbox) {
            const current = response.headers.get('X-Evo-Project');
            if (!current) throw new Error('服务未返回当前项目标识，请重新启动 EvoAgent');
            if (token && token !== current) stop();
            token = current;
        }
        return result;
    }

    return {
        get changed() { return changed; },
        request: (route, payload) => send(route, payload, false),
        blob: route => send(route, undefined, true),
    };
}

// Only shorten Windows device prefixes for display. Keep API paths intact for identity and writes.
function displayPath(path) {
    return path.replace(/^\\\\\?\\UNC\\/i,'\\\\').replace(/^\\\\\?\\(?=[a-z]:\\)/i,'');
}
