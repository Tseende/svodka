// The same small settings resource is used by the main and settings windows.
async function libraryRequest(path, method = 'GET', body) {
    const response = await fetch('/api/' + path, { method, cache: 'no-store',
        ...(body && { headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) }) });
    if (response.status === 204) return;
    const data = await response.json().catch(() => ({}));
    if (!response.ok) throw new Error(data.detail || 'Не удалось обновить историю встреч.');
    return data;
}

function libraryDialog(title, fields, submit, saveLabel = 'Сохранить') {
    const dialog = historyElement('dialog', 'library-dialog');
    dialog.setAttribute('aria-label', title);
    const form = historyElement('form');
    const error = historyElement('small', 'dialog-error');
    error.setAttribute('role','alert');
    const cancel = historyElement('button','btn btn-quiet','Отмена');
    cancel.type = 'button';
    cancel.onclick = () => dialog.close();
    const save = historyElement('button','btn btn-primary',saveLabel);
    const footer = historyElement('footer');
    footer.append(cancel, save);
    form.append(historyElement('h3','',title), ...fields, error, footer);
    form.onsubmit = async event => {
        event.preventDefault();
        if (save.disabled) return;
        save.disabled = cancel.disabled = true;
        try { await submit(); dialog.close(); }
        catch (e) { error.textContent = e.message; save.disabled = cancel.disabled = false; }
    };
    dialog.oncancel = event => { if (save.disabled) event.preventDefault(); };
    dialog.append(form);
    document.body.append(dialog);
    dialog.onclose = () => dialog.remove();
    dialog.showModal();
}

const meetingLibrary = (() => {
    const scope = document.getElementById('folderScope');
    if (!scope) return;
    const folderActions = document.getElementById('folderActions');
    let folders = [];
    let folder = '';
    let refreshToken = 0;
    function fill(select, first, value) {
        select.replaceChildren(new Option(first, ''));
        for (const f of folders) select.add(new Option(f.name + (f.shared ? ' · MCP' : ''), f.id));
        select.value = String(value || '');
    }
    function selectFolder(value) {
        folder = String(value || '');
        fill(scope, 'Все встречи', folder);
        scope.title = scope.selectedOptions[0].text;
        folderActions.hidden = !folder;
        folderActions.value = '';
        clearTranscriptHits();
        void loadHistory();
    }
    async function refresh(next) {
        const token = ++refreshToken;
        const data = await libraryRequest('library');
        if (token !== refreshToken) return;
        folders = data.folders.map(f => ({...f,shared: Boolean(data.mcp && f.shared)}));
        next ??= folder;
        selectFolder(folders.some(f => f.id === Number(next)) ? next : '');
    }
    function edit(current) {
        const input = historyElement('input');
        input.value = current?.name || '';
        input.placeholder = 'Название папки';
        input.setAttribute('aria-label', input.placeholder);
        input.required = true;
        input.maxLength = 80;
        libraryDialog(current ? 'Переименовать папку' : 'Новая папка', [input], async () => {
            const result = await libraryRequest('folders','POST',{ id:current?.id, name:input.value });
            await refresh(result.id);
        });
    }
    document.getElementById('newFolder').onclick = () => edit();
    scope.onchange = () => selectFolder(scope.value);
    folderActions.onchange = async () => {
        const action = folderActions.value;
        const current = folders.find(f => f.id === Number(folder));
        folderActions.value = '';
        if (!current) return;
        if (action === 'rename') return edit(current);
        if (action === 'delete') {
            if (!confirm('Удалить папку «' + current.name + '»? Встречи останутся в общей истории без папки.')) return;
            try { await libraryRequest('folders/' + folder,'DELETE'); await refresh(''); }
            catch (e) { showError(e.message); }
        }
    };
    function addMove(actions,item) {
        if (!folders.length) return;
        const move = historyElement('button','icon-button icon-button-small');
        move.title = 'Переместить в папку';
        move.setAttribute('aria-label',move.title);
        move.append(appIcon('i-folder'));
        move.onclick = () => {
            const select = historyElement('select');
            select.setAttribute('aria-label','Папка встречи');
            fill(select, 'Без папки', item.folder_id);
            select.onchange = () => { select.title = select.selectedOptions[0]?.text || ''; };
            select.onchange();
            libraryDialog('Переместить встречу',[select],async () => {
                await libraryRequest('history/' + item.id + '/folder','PUT',{folder_id:Number(select.value)||null});
                await loadHistory();
            },'Переместить');
        };
        actions.append(move);
    }
    window.addEventListener('storage', e => {
        if (e.key === 'svodka.library') void refresh().catch(e => showError(e.message));
    });
    return {get folder(){return folder;}, callFolder:'', showAll:()=>selectFolder(''), refresh, addMove, fill};
})();

function mcpClientConfig(client, command, args) {
    const server = {command,args};
    const options = {
        codex: {
            file: 'config.toml',
            config: '[mcp_servers.svodka]\ncommand = ' + JSON.stringify(command) + '\nargs = ' + JSON.stringify(args),
            check: 'codex mcp get svodka',
        },
        claude: {
            file: '.mcp.json',
            config: JSON.stringify({mcpServers:{svodka:server}},null,2),
            check: 'claude mcp get svodka',
        },
        hermes: {
            file: 'config.yaml',
            config: 'mcp_servers:\n  svodka: ' + JSON.stringify(server),
            check: 'hermes mcp test svodka',
        },
    };
    return options[client] || options.codex;
}

(function librarySettings() {
    const get = id => document.getElementById(id);
    const keep = get('keepPlayback');
    if (!keep) return;
    const mcp = get('enableMcp'), shared = get('sharedFolders');
    const status = get('libraryStatus'), mcpStatus = get('mcpStatus');
    const accessState = get('mcpAccessState'), client = get('mcpClient');
    const configBlock = get('mcpConfig'), copy = get('copyMcpConfig');
    const retry = get('retryLibrary'), copyStatus = get('mcpCopyStatus');
    const setKeep = initSettingsSwitch(keep), setMcp = initSettingsSwitch(mcp);
    let saving = false, generation = 0, snapshot = null;
    const selected = () => Array.from(shared.querySelectorAll('input:checked'), el => Number(el.value));
    function lock(value) {
        keep.disabled = mcp.disabled = value;
        shared.querySelectorAll('input').forEach(input => input.disabled = value || !mcp.checked);
        client.disabled = copy.disabled = value || !mcp.checked;
        syncCustomSelect(client);
    }
    function renderConfig() {
        if (!snapshot) return;
        const {command,args} = snapshot;
        const value = mcpClientConfig(client.value,command,args);
        get('mcpConfigFile').textContent = value.file;
        configBlock.textContent = value.config;
        get('mcpCheckCommand').textContent = value.check;
        get('mcpConfigHelp').textContent = client.value === 'codex'
            ? 'Добавьте этот блок в config.toml Codex. Другие серверы оставьте как есть.'
            : 'Добавьте запись svodka в раздел серверов файла ' + value.file + '. Не заменяйте существующие настройки.';
        copyStatus.textContent = '';
        copyStatus.classList.remove('is-error');
    }
    function renderAccess() {
        const count = selected().length;
        const on = mcp.checked;
        accessState.textContent = on ? 'Разрешено папок: ' + count : 'Выключено';
        accessState.classList.toggle('is-on', on);
        get('mcpFolderPanel').hidden = !on;
        get('mcpClientPanel').hidden = !on;
        const remembered = get('mcpRemembered');
        remembered.hidden = on || !count;
        remembered.textContent = 'Запомнено папок: ' + count + '. При включении чтение снова станет доступно.';
    }
    function render(data) {
        snapshot = data;
        setMcp(Boolean(data.mcp),false);
        setKeep(Boolean(data.retain_audio),false);
        shared.replaceChildren();
        if (!data.folders.length) shared.textContent = 'Папок пока нет. Создайте папку в боковой панели основного окна Svodka.';
        for (const folder of data.folders) {
            const input = document.createElement('input');
            input.type = 'checkbox';
            input.value = folder.id;
            input.checked = Boolean(folder.shared);
            const label = document.createElement('label');
            label.append(input, folder.name);
            shared.append(label);
        }
        renderConfig();
        renderAccess();
    }
    async function load(preserveError = false) {
        if (saving) return;
        const ticket = ++generation;
        lock(true);
        try {
            const data = await libraryRequest('library');
            if (ticket !== generation) return;
            render(data);
            retry.hidden = true;
            if (!preserveError) {
                for (const el of [status,mcpStatus]) {
                    el.classList.remove('is-error');
                    el.textContent = '';
                }
            }
            lock(false);
        } catch (e) {
            if (ticket !== generation) return;
            snapshot = null;
            accessState.textContent = 'Не удалось проверить доступ';
            accessState.classList.remove('is-on');
            get('mcpFolderPanel').hidden = get('mcpClientPanel').hidden = true;
            retry.hidden = false;
            for (const el of [status,mcpStatus]) {
                el.textContent = 'Не удалось загрузить настройки. ' + e.message;
                el.classList.add('is-error');
            }
            lock(true);
        }
    }
    async function save(control, feedback) {
        if (saving || !snapshot) return;
        generation++;
        saving = true;
        const focused = document.activeElement === control;
        const request = {mcp:mcp.checked,retain_audio:keep.checked,shared:selected()};
        lock(true);
        feedback.classList.remove('is-error');
        feedback.textContent = 'Сохраняем…';
        try {
            await libraryRequest('library','PUT',request);
            // Reflect the confirmed result, not a permission that might have failed to save.
            snapshot.mcp = request.mcp;
            snapshot.retain_audio = request.retain_audio;
            renderAccess();
            localStorage.setItem('svodka.library', String(Date.now()));
            feedback.textContent = 'Сохранено';
            lock(false);
        } catch (e) {
            feedback.textContent = 'Не удалось сохранить. ' + e.message;
            feedback.classList.add('is-error');
            saving = false;
            await load(true);
        } finally {
            saving = false;
            if (focused && document.activeElement === document.body) {
                if (control.isConnected) control.focus({preventScroll:true});
                else mcp.focus({preventScroll:true});
            }
        }
    }
    keep.addEventListener('change',()=>void save(keep,status));
    mcp.addEventListener('change',()=>void save(mcp,mcpStatus));
    shared.addEventListener('change',event=>{
        if (event.target.matches('input[type="checkbox"]') && mcp.checked) void save(event.target,mcpStatus);
    });
    client.addEventListener('change',renderConfig);
    retry.addEventListener('click',()=>void load());
    copy.addEventListener('click',async ()=>{
        try {
            if (window.__openSpeekInvoke) await window.__openSpeekInvoke('copy_text', {text:configBlock.textContent});
            else if (navigator.clipboard?.writeText) await navigator.clipboard.writeText(configBlock.textContent);
            else {
                const range = document.createRange();
                range.selectNodeContents(configBlock);
                const selection = window.getSelection();
                selection.removeAllRanges();
                selection.addRange(range);
                if (!document.execCommand('copy')) throw new Error();
                selection.removeAllRanges();
            }
            copyStatus.textContent = 'Конфигурация скопирована.';
            copyStatus.classList.remove('is-error');
        } catch (_) {
            copyStatus.textContent = 'Не удалось скопировать. Выделите текст и скопируйте вручную.';
            copyStatus.classList.add('is-error');
        }
    });
    window.addEventListener('focus',()=>void load());
    window.addEventListener('storage',e=>{if(e.key==='svodka.library')void load();});
    void load();
})();
