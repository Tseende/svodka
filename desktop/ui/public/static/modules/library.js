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
    const historyPanel = document.createElement('div');
    historyPanel.id = 'folderHistory';
    const loose = document.getElementById('looseHistory');
    let destinationId = '';
    function setDestination(id) {
        const target = folders.find(item => String(item.id) === id);
        destinationId = target ? id : '';
        const label = document.getElementById('meetingDestination');
        label.textContent = target ? 'Папка · ' + target.name + (target.shared ? ' · MCP' : '') : '';
        label.title = label.textContent;
    }
    let draggedMeeting = null;
    let moveTimer;
    let folders = [];
    let folder = '';
    let refreshToken = 0;
    function fill(select, first, value) {
        select.replaceChildren(new Option(first, ''));
        for (const f of folders) select.add(new Option(f.name + (f.shared ? ' · MCP' : ''), f.id));
        select.value = String(value || '');
    }
    let folderRequest = 0;
    async function loadFolder(append = false) {
        const token = ++folderRequest;
        historyPanel.hidden = Boolean(historyQuery);
        if (!folder || historyQuery) return;
        const offset = append ? historyPanel.querySelectorAll('.history-row').length : 0;
        const params = new URLSearchParams({folder_id:folder,limit:String(HISTORY_LIMIT),offset:String(offset)});
        if (oldestFirst) params.set('oldest','true');
        const more = historyElement('button','nav-item history-more','Показать ещё');
        more.type = 'button';
        more.onclick = () => { more.disabled = true; void loadFolder(true); };
        try {
            const data = await libraryRequest('history?' + params);
            if (token !== folderRequest) return;
            if (data.status !== 'success') throw new Error();
            if (!append) historyPanel.replaceChildren();
            historyPanel.querySelector('.history-more')?.remove();
            for (const item of data.history) historyPanel.append(buildHistoryRow(item));
            if (!offset && !data.history.length) historyPanel.append(historyElement('p','history-empty','В папке пока нет встреч.'));
            if (data.history.length >= HISTORY_LIMIT) historyPanel.append(more);
            syncRecentSelection();
        } catch {
            if (token !== folderRequest) return;
            more.textContent = 'Не удалось загрузить. Повторить';
            more.onclick = () => void loadFolder();
            historyPanel.replaceChildren(more);
        }
    }

    function selectFolder(value) {
        const previous = folder;
        folder = String(value || '');
        const restoreFocus = scope.contains(document.activeElement);
        historyPanel.replaceChildren();
        scope.replaceChildren();
        scope.hidden = !folders.length;
        for (const item of folders) {
            const id = String(item.id);
            const row = historyElement('div', 'folder-row');
            const button = historyElement('button', 'nav-item');
            button.type = 'button';
            button.dataset.folderId = id;
            button.title = item.name;
            button.append(appIcon(id && id === folder ? 'i-folder-open' : 'i-folder'), historyElement('span','folder-name',item.name));
            if (item.shared) button.append(historyElement('small','folder-shared','MCP'));
            button.onclick = () => selectFolder(folder === id ? '' : id);
            row.append(button);
            if (id === folder) button.setAttribute('aria-current','true');
            scope.append(row);
            button.setAttribute('aria-expanded',String(id === folder));
            const menu = folderActions.cloneNode(true);
            menu.removeAttribute('id');
            menu.hidden = false;
            menu.className = 'folder-menu';
            menu.setAttribute('aria-label','Действия папки «' + item.name + '»');
            menu.onchange = () => {
                const action = menu.value;
                menu.value = '';
                void folderAction(item,action);
            };
            const create = historyElement('button','icon-button folder-create');
            create.type = 'button';
            create.title = 'Новая встреча в папке «' + item.name + '»';
            create.setAttribute('aria-label',create.title);
            create.append(appIcon('i-new-transcript'));
            create.onclick = () => {
                if (startNewTranscript()) {
                    setDestination(id);
                    selectFolder(id);
                }
            };
            row.append(menu, create);
            enableDrop(row,item);
            if (id === folder) scope.append(historyPanel);
        }
        const selected = scope.querySelector('.folder-row [aria-current]');
        if (restoreFocus) (selected || Array.from(scope.querySelectorAll('.folder-row .nav-item'))
            .find(button => button.dataset.folderId === previous))?.focus({preventScroll:true});
        if (!scope.hidden) selected?.scrollIntoView({block:'nearest'});
        void loadFolder();
    }
    async function refresh(next) {
        const token = ++refreshToken;
        const data = await libraryRequest('library');
        if (token !== refreshToken) return;
        folders = data.folders.map(f => ({...f,shared: Boolean(data.mcp && f.shared)}));
        setDestination(destinationId);
        next ??= folder;
        selectFolder(folders.some(f => f.id === Number(next)) ? next : '');
        await loadHistory({skipFolder:true});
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
    async function folderAction(current,action) {
        if (action === 'rename') return edit(current);
        if (action !== 'delete' || !confirm('Удалить папку «' + current.name + '»? Встречи останутся в общей истории без папки.')) return;
        try {
            await libraryRequest('folders/' + current.id,'DELETE');
            await refresh(String(current.id) === folder ? '' : folder);
        } catch (e) { showError(e.message); }
    }

    async function moveMeeting(item,destination) {
        await libraryRequest('history/' + item.id + '/folder','PUT',{folder_id:destination?.id ?? null});
        const status = document.getElementById('moveStatus');
        status.textContent = destination ? 'Перемещено в «' + destination.name + '»' : 'Встреча убрана из папки';
        clearTimeout(moveTimer);
        moveTimer = setTimeout(() => { status.textContent = ''; },3000);
        await loadHistory();
    }

    function enableDrop(row,destination) {
        const accepts = () => draggedMeeting && !scope.disabled &&
            Number(draggedMeeting.folder_id || 0) !== Number(destination?.id || 0) && (destination || !historyQuery);
        row.ondragover = event => {
            if (!accepts()) return;
            event.preventDefault();
            event.dataTransfer.dropEffect = 'move';
            row.classList.add('drop-target');
        };
        row.ondragleave = event => {
            if (!row.contains(event.relatedTarget)) row.classList.remove('drop-target');
        };
        row.ondrop = async event => {
            row.classList.remove('drop-target');
            if (!accepts()) return;
            event.preventDefault();
            const item = draggedMeeting;
            draggedMeeting = null;
            if (destination?.shared && !confirm('Переместить встречу в «' + destination.name + '»? Подключённые через MCP приложения смогут читать её содержимое.')) return;
            try { await moveMeeting(item,destination); }
            catch (e) { showError(e.message); }
        };
    }

    function enableDrag(button,item) {
        button.draggable = true;
        button.ondragstart = event => {
            if (scope.disabled) return event.preventDefault();
            draggedMeeting = item;
            event.dataTransfer.effectAllowed = 'move';
            event.dataTransfer.setData('application/x-svodka-meeting',String(item.id));
        };
        button.ondragend = () => {
            draggedMeeting = null;
            scope.querySelectorAll('.drop-target').forEach(row => row.classList.remove('drop-target'));
        };
    }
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
                const destination = folders.find(f => String(f.id) === select.value);
                if (select.value && !destination) throw new Error('Папка больше недоступна.');
                await moveMeeting(item,destination);
            },'Переместить');
        };
        actions.append(move);
    }
    window.addEventListener('storage', e => {
        if (e.key === 'svodka.library') void refresh().catch(e => showError(e.message));
    });
    enableDrop(loose,null);
    return {get folder(){return destinationId;}, setDestination, loadFolder, callFolder:'', refresh, addMove, enableDrag, fill};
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
        accessState.textContent = on ? (count ? 'Разрешено папок: ' + count : 'Нет открытых папок') : 'Выключено';
        accessState.classList.toggle('is-on', on && count > 0);
        get('mcpFolderPanel').hidden = !on;
        get('mcpClientPanel').hidden = !on;
        const remembered = get('mcpRemembered');
        remembered.hidden = on ? count > 0 : !count;
        remembered.textContent = on ? 'Папки не выбраны. Ассистент не видит встреч.' : 'Запомнено папок: ' + count + '. При включении чтение снова станет доступно.';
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
