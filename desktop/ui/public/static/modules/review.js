const transcriptReview = (() => {
    let record = {};
    function set(meta,id) {
        record = { ...meta, id, revision:meta.revision || 0 };
    }

    async function apply(target,change) {
        if (target.id !== currentAnalysisId || analysisInProgress) throw new Error('Встреча уже изменилась.');
        await libraryRequest('history/' + target.id + '/edit','POST',{revision:target.revision,...change});
        void loadHistory();
        if (target.id !== currentAnalysisId || !await loadAnalysisDetail(target.id,true)) return;
        selectResultView('transcript');
        if (change.index != null) await openTranscriptHit({analysis_id:target.id,segment_idx:change.index});
    }

    function edit(index,segment,speaker) {
        const target = record;
        const name = historyElement('input');
        name.maxLength = 80;
        name.value = speaker;
        name.placeholder = 'Имя спикера';
        name.setAttribute('aria-label',name.placeholder);
        const text = historyElement('textarea');
        text.value = segment.text;
        text.required = true;
        text.setAttribute('aria-label','Текст реплики');
        const all = historyElement('input');
        all.type = 'checkbox';
        const nameLabel = historyElement('label','review-field-label','Спикер');
        nameLabel.append(name);
        const textLabel = historyElement('label','review-field-label','Реплика');
        textLabel.append(text);
        const rename = historyElement('label');
        rename.append(all, ' Переименовать «' + speaker + '» во всей встрече');
        rename.hidden = true;
        name.oninput = () => {
            rename.hidden = !speaker || !name.value.trim() || name.value.trim() === speaker;
            if (rename.hidden) all.checked = false;
        };
        libraryDialog('Реплика · ' + formatHitTime(segment.start_ms),[nameLabel,rename,textLabel],async () => {
            if (!text.value.trim() || name.value.includes(':')) throw new Error('Укажите текст и имя без двоеточия.');
            await apply(target,{action:'change',index,text:text.value.replace(/[\r\n]+/g,' '),speaker:name.value,all:all.checked});
        });
        text.focus();
    }

    function decorate(turn,index,segment,speaker) {
        const heading = turn.querySelector('.transcription-turn-heading');
        const time = heading.querySelector('button.transcription-time');
        if (time) {
            time.title = 'Прослушать реплику';
            time.classList.add('clip-time');
            time.onclick = () => meetingPlayer.fragment(segment,time);
        }
        const pencil = historyElement('button','icon-button icon-button-small edit-turn');
        pencil.title = 'Изменить реплику или спикера';
        pencil.setAttribute('aria-label',pencil.title);
        pencil.append(appIcon('i-pencil'));
        pencil.onclick = () => edit(index,segment,speaker);
        heading.append(pencil);
    }

    async function enable(body,timing) {
        const target = record;
        if (!target.id || target.source_kind === 'text') return;
        const wrap = body.closest('.transcription-wrap');
        const actions = historyElement('div','review-actions');
        try {
            if (timing === 'exact') {
                const {segments} = await libraryRequest('history/' + target.id + '/segments');
                if (!body.isConnected || target.id !== currentAnalysisId || !segments?.length) return;
                feedShowTimedTranscript(body,segments);
                const toggle = wrap.querySelector('.transcription-view-toggle');
                toggle.before(actions);
                actions.append(toggle);
                const editMode = historyElement('button','btn btn-small btn-quiet','Править расшифровку');
                editMode.setAttribute('aria-pressed','false');
                editMode.onclick = () => {
                    const active = wrap.classList.toggle('is-reviewing');
                    if (active && body.dataset.timed !== 'true') feedShowTimedTranscript(body,segments);
                    toggle.disabled = active;
                    editMode.setAttribute('aria-pressed',String(active));
                    editMode.textContent = active ? 'Готово' : 'Править расшифровку';
                };
                actions.append(editMode);
            } else {
                const editText = historyElement('button','btn btn-small btn-quiet','Изменить текст');
                editText.onclick = () => {
                    const text = historyElement('textarea');
                    text.value = currentTranscription;
                    text.setAttribute('aria-label','Расшифровка');
                    const hint = historyElement('small','','Сохраните все имеющиеся таймкоды без изменений.');
                    libraryDialog('Изменить расшифровку',timing === 'approximate' ? [hint,text] : [text],
                        () => apply(target,{action:'text',text:text.value}));
                };
                body.before(actions);
                actions.append(editText);
            }
            let restoreActions = actions;
            if (target.edited) {
                restoreActions = historyElement('details', 'review-restore');
                restoreActions.append(historyElement('summary', '', 'Отмена правок'));
                actions.append(restoreActions);
            }
            if (Number(target.raw_available)) {
                const raw = historyElement('button','btn btn-small btn-quiet','Восстановить исходную расшифровку');
                raw.onclick = async () => {
                    if (!confirm('Вернуть текст распознавания до ИИ-правки? Ручные правки будут отменены. Если есть отчёт, он станет устаревшим.')) return;
                    raw.disabled = true;
                    try { await apply(target,{action:'restore_raw'}); }
                    catch (e) { showError(e.message); raw.disabled = false; }
                };
                restoreActions.append(raw);
            }
            if (!target.edited) return;
            for (const [label,action] of [['Отменить правку','undo'],['Отменить все ручные правки','restore']]) {
                const button = historyElement('button','btn btn-small btn-quiet',label);
                button.onclick = async () => {
                    if (action === 'restore' && !confirm('Отменить все ручные правки этой встречи?')) return;
                    button.disabled = true;
                    try { await apply(target,{action}); }
                    catch (e) { showError(e.message); button.disabled = false; }
                };
                restoreActions.append(button);
            }
        } catch { if (body.isConnected) feedNote('Не удалось загрузить реплики. Откройте встречу заново.', 'error'); }
    }

    function stale(target) {
        const notice = historyElement('div','review-notice transcript-action');
        const label = historyElement('span','','Текст изменился. Отчёт составлен по предыдущей версии.');
        const button = historyElement('button','btn btn-small btn-quiet','Обновить отчёт');
        button.onclick = async () => {
            if (analysisInProgress || currentAnalysisId !== target.id) return;
            analysisInProgress = button.disabled = true;
            button.textContent = 'Обновляем…';
            updatePrimaryActionState();
            try {
                await requestSavedReport(target.id,requestTimeoutSignal(610000),target);
                label.textContent = '';
            } catch (e) {
                if (e.name !== 'ConsentCancelled') label.textContent = e.message + ' Предыдущий отчёт сохранён.';
                return;
            } finally {
                analysisInProgress = button.disabled = false;
                button.textContent = 'Обновить отчёт';
                updatePrimaryActionState();
            }
            if (target.id === currentAnalysisId) await loadAnalysisDetail(target.id,true);
        };
        notice.append(label,button);
        feedEl.prepend(notice);
    }

    function link(content) {
        const target = record;
        if (target.report_stale) stale(target);
        if (!target.indexed_report || !target.id) return;
        const walker = document.createTreeWalker(content.querySelector('.analysis-text'),NodeFilter.SHOW_TEXT);
        const nodes = [];
        while (walker.nextNode()) {
            if (!walker.currentNode.parentElement.closest('a,code,pre,button')) nodes.push(walker.currentNode);
        }
        for (const node of nodes) {
            let offset = 0;
            const fragment = document.createDocumentFragment();
            for (const match of node.data.matchAll(/\[([1-9]\d{0,4})\]/g)) {
                const line = Number(match[1]);
                if (!Number.isInteger(target.source_count) || line > target.source_count) continue;
                const button = historyElement('button','turn-link',match[0]);
                button.title = 'К реплике ' + line;
                button.onclick = async () => {
                    if (target.id !== currentAnalysisId) return;
                    const turn = await openTranscriptHit({analysis_id:target.id,segment_idx:line-1});
                    if (target.id !== currentAnalysisId) return;
                    turn?.querySelector('button.clip-time')?.click();
                };
                fragment.append(node.data.slice(offset,match.index),button);
                offset = match.index + match[0].length;
            }
            if (offset) node.replaceWith(fragment,node.data.slice(offset));
        }
    }

    return {set,enable,decorate,link};
})();
