// File handles and the pending list live only in this window. The backend
// checkpoints each finished meeting independently, including a failed report.
const importQueue = (() => {
    const panel = document.getElementById('importQueue');
    let items = [];
    let running = false;
    let lastMode = true;
    let lastCleanup = false;
    let destination;
    let started = false;

    function select(files) {
        if (analysisInProgress || pendingAudioJob || !files.length) return;
        if (files.length > 1 && files.some(isTextFile)) {
            showError('Выберите только аудио и видео. Текстовые файлы открываются по одному.');
            return;
        }
        hideError();
        clear();
        if (files.length > 1) {
            items = files.map(file => ({file,state:'waiting'}));
            render();
        }
        showSelectedFile(files[0]);
        if (items.length) fileInfo.textContent = 'Файлов в очереди · ' + items.length;
    }

    function clear() {
        if (running) return;
        items = [];
        started = false;
        destination = undefined;
        panel.replaceChildren();
        panel.hidden = true;
    }

    async function cancel(item) {
        if (item.state === 'waiting') item.state = 'cancelled';
        else {
            item.cancel = true;
            if (item.job) {
                try {
                    const response = await fetch(AUDIO_JOB_ENDPOINT + '/' + encodeURIComponent(item.job), {method:'DELETE'});
                    if (!response.ok) {
                        item.cancel = false;
                        item.locked = true;
                        item.note = 'Сохранение';
                    }
                } catch { item.cancel = false; }
            }
        }
        render();
        updatePrimaryActionState();
    }

    function render() {
        panel.hidden = !items.length;
        const finished = items.filter(item => item.state === 'done').length;
        const summary = historyElement('div','queue-summary','Готово ' + finished + ' из ' + items.length);
        summary.setAttribute('role','status');
        const list = historyElement('div','queue-list');
        const status = {waiting:'В очереди', running:'Подготовка',done:'Готово', failed:'Ошибка',cancelled:'Отменено'};
        for (const item of items) {
            const row = historyElement('div','queue-item');
            row.dataset.state = item.state;
            const name = historyElement('span','queue-name',item.file.name);
            name.title = item.file.name;
            const label = historyElement('span','queue-state',item.note || status[item.state]);
            const button = historyElement('button','btn btn-quiet btn-small');
            button.type = 'button';
            if (item.state === 'done') {
                button.textContent = 'Открыть';
                button.disabled = running;
                button.onclick = () => loadAnalysisDetail(item.id);
            } else if (['failed','cancelled'].includes(item.state)) {
                button.textContent = item.job ? 'Проверить' : 'Повторить';
                button.disabled = running;
                button.onclick = () => {
                    item.state = 'waiting';
                    item.locked = false;
                    item.cancel = false;
                    item.note = '';
                    render();
                    updatePrimaryActionState();
                    if (started) void run(lastMode,[item],lastCleanup);
                };
            } else {
                button.textContent = item.cancel ? 'Отмена…' : 'Отменить';
                button.disabled = Boolean(item.cancel || item.locked);
                button.hidden = Boolean(item.locked);
                button.onclick = () => cancel(item);
            }
            button.setAttribute('aria-label', button.textContent + ' · ' + item.file.name);
            row.append(name,label,button);
            list.append(row);
        }
        const scroll = panel.lastElementChild?.scrollTop || 0;
        panel.replaceChildren(summary,list);
        list.scrollTop = scroll;
        const current = list.querySelector('[data-state=running]');
        if (current && current.offsetTop > list.scrollTop + list.clientHeight - current.offsetHeight) {
            list.scrollTop = current.offsetTop - list.clientHeight + current.offsetHeight;
        }
    }

    async function processFile(item, fields) {
        item.state = 'running';
        item.note = '';
        render();
        try {
            if (!item.job) {
                const form = new FormData();
                for (const [k,v] of fields) form.append(k,v);
                form.append('file',item.file);
                item.job = await submitAudioJob(form,null,requestTimeoutSignal(300000));
                if (item.cancel) await cancel(item);
            }
            const result = await pollAudioJob(item.job,requestTimeoutSignal(7300000), (r,processing) => {
                if (!processing) { item.job = null; return; }
                if (r.progress?.phase === 'reporting') item.locked = true;
                const phase = {transcribing:'Распознавание',waiting_for_speakers:'Разделение голосов',
                    formatting:'Подготовка текста',reporting:'Отчёт'}[r.progress?.phase] || 'Подготовка';
                if (item.note !== phase) { item.note = phase; render(); }
            });
            if (!result.history_id) throw new Error('Встреча не сохранена.');
            item.id = result.history_id;
            item.state = 'done';
            item.note = result.status === 'transcribed' && !lastMode ? 'Текст сохранён без отчёта' :
                result.metadata?.transcription_partial ? 'Часть записи' :
                result.warnings?.find(w => w.includes('без копии аудио')) || '';
            void loadHistory();
        } catch (e) {
            if (e.httpStatus) item.job = null;
            item.state = item.cancel && e.httpStatus === 409 ? 'cancelled' : 'failed';
            item.note = item.state === 'failed' ? e.message : '';
            item.cancel = false;
        }
        render();
    }

    async function run(only,batch = items,cleanup = cleanupEnabled()) {
        if (running || analysisInProgress || pendingAudioJob || recoveryDeleting) return;
        const pending = batch.filter(item => item.state === 'waiting');
        if (!pending.length) return;
        running = analysisInProgress = true;
        lastMode = only;
        lastCleanup = cleanup;
        hideError();
        updatePrimaryActionState();
        const fields = new FormData();
        const mode = transcriptionModeSelect.value;
        const folder = destination ?? meetingLibrary.folder;
        try {
            if (folder) fields.set('folder_id',folder);
            fields.set('batch','true');
            fields.set('analysis_type',analysisType.value);
            fields.set('length_mode',lengthMode.value || 'Medium');
            fields.set('transcription_mode',mode);
            fields.set('transcribe_only',String(only));
            fields.set('cleanup_transcript',String(cleanup));
            if (pending.some(item => !item.job)) {
                const count = 'Файлов в очереди: ' + pending.length + '. ';
                if (mode === CLOUD_TRANSCRIPTION_MODE) await authorizeCloudAudio(fields,count);
                if (!only || cleanup) {
                    const purpose = [cleanup && 'правки', !only && 'создания отчёта'].filter(Boolean).join(' и ');
                    const route = await confirmTextDestination(count + 'Отправить текст каждого файла для ' + purpose + '?');
                    fields.set('confirmed_text_route',JSON.stringify(route));
                }
            }
            destination = folder;
            started = true;
            for (const item of pending) {
                if (item.state === 'waiting') await processFile(item,fields);
            }
        } catch (e) {
            if (e.name !== 'ConsentCancelled') showError(e.message);
        }
        finally {
            running = analysisInProgress = false;
            render();
            updatePrimaryActionState();
        }
    }

    function forget(id) {
        const item = items.find(item => item.state === 'done' && item.id === id);
        if (!item) return;
        item.id = null;
        item.state = 'cancelled';
        item.note = 'Удалено из истории';
        render();
    }

    return { select, clear, run, forget, get active(){return items.length > 0;},
        get running(){return running;}, get finished(){return items.length > 0 && !items.some(i=>i.state==='waiting');},
        fileFor:id => items.find(i=>i.state==='done' && i.id===id)?.file };
})();
