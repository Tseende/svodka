// Startup only reads local metadata. A saved intent describes a previous attempt, not consent.
let recoveryDrafts = [], recoveryGeneration = 0, recoveryDeleting = false, recoveryTimer = null;
const DRAFT_STATES = Object.freeze({
    saved: 'Запись сохранена', interrupted: 'Расшифровка прервана', failed: 'Не удалось расшифровать',
    partial: 'Расшифровка сохранена частично', transcribing: 'Идёт расшифровка', audio_missing: 'Аудиофайл не найден', audio_copy_pending:'Текст сохранён · копия аудио не готова',
});
const retryableDraft = d => ['saved', 'interrupted', 'failed', 'partial'].includes(d.state);
function draftTitle(d) {
    const date = new Date(Number(d.created_at) * 1000);
    return Number.isFinite(date.getTime()) ? date.toLocaleString('ru-RU', {
        day: '2-digit', month: '2-digit', hour: '2-digit', minute: '2-digit',
    }) : 'Сохранённая запись';
}

// The same snapshot shown in the prompt is sent to the backend. A setting
// change while the dialog is open must lead to rejection, never a new destination.
async function confirmTextDestination(purpose, { routeKey = 'analysis_route', stillCurrent = () => true } = {}) {
    const route = (await requestSettings())[routeKey];
    if (!stillCurrent()) throw new Error('Встреча уже изменилась.');
    if (!route?.provider || !route.model || !route.revision) {
        throw new Error('В настройках выберите подключение и модель для текста.');
    }
    if (route.provider === 'ollama') return route;
    const label = [route.provider, route.upstream, route.model].filter(Boolean).join(' → ');
    if (!window.confirm(purpose + '\nПолучатель: ' + label + '. Продолжить?')) {
        throw new DOMException('Отправка текста отменена.', 'ConsentCancelled');
    }
    return route;
}

async function authorizeCloudAudio(fields, batch = '') {
    const route = (await requestSettings()).cloud_audio_route;
    if (!route?.provider || !route.model || !route.revision) {
        throw new Error('В настройках выберите подключение и модель для облачной расшифровки.');
    }
    if (!window.confirm((batch ? batch + 'Отправить все аудиофайлы для облачной расшифровки: ' : 'Отправить аудио этой записи для облачной расшифровки: ') + route.provider + ' → ' + route.model + '?')) {
        throw new DOMException('Отправка аудио отменена. Для работы без облака выберите локальную расшифровку.', 'ConsentCancelled');
    }
    fields.set('confirm_cloud_audio', 'true');
    fields.set('cloud_audio_route', JSON.stringify(route));
}

function draftRequest(d, cloud) {
    const fields = new FormData();
    fields.set('source_kind', 'call_recording');
    fields.set('transcribe_only', 'true');
    fields.set('cleanup_transcript', 'false');
    fields.set('transcription_mode', cloud ? 'cloud' : 'local');
    // Keep only local channel hints. Routing/model/report/consent are never restored from intent.
    const intent = d.intent || {};
    if (['mixed', 'rm_left_employee_right'].includes(intent.speaker_layout)) fields.set('speaker_layout', intent.speaker_layout);
    const participants = Number(intent.participant_count);
    if (Number.isInteger(participants) && participants > 0 && participants <= 100) {
        fields.set('participant_count', String(participants));
    }
    return fields;
}

async function retryDraft(d, cloud) {
    if (!retryableDraft(d) || analysisInProgress || pendingAudioJob || recoveryDeleting || !canSwitchTranscript()) return;
    await runAnalysis({ source: { label: 'Запись · ' + draftTitle(d), sub: '' }, transcribeOnly: true,
        draftId: d.id, retryFields: draftRequest(d, cloud) });
}

function recoveryButton(label, fn, disabled = false) {
    const el = historyElement('button', 'btn btn-quiet btn-small', label);
    el.type = 'button'; el.disabled = disabled;
    el.addEventListener('click', fn);
    return el;
}

async function retainDraftAudio(d) {
    if (recoveryDeleting || analysisInProgress || pendingAudioJob) return;
    recoveryDeleting = true;
    renderRecoveryDrafts(d.id);
    try {
        const response = await fetch(API_BASE_URL + '/api/recording-drafts/' + encodeURIComponent(d.id) + '/retain', {
            method:'POST', signal:requestTimeoutSignal(300000)
        });
        if (!response.ok) throw new Error('Не удалось создать копию аудио. Исходная запись сохранена.');
        void loadHistory();
    } catch (error) { showError(error.message); }
    finally { recoveryDeleting = false; await loadRecoveryDrafts(d.id); }
}
function appendDraftDownload(actions, d) {
    const feedback = historyElement('span', 'draft-export-status');
    feedback.role = 'status';
    const download = recoveryButton('', async () => {
        if (download.disabled) return;
        download.disabled = true;
        feedback.textContent = '';
        try {
            if (await window.__openSpeekInvoke('export_recording', { recordingId: d.id })) {
                feedback.textContent = 'Копия WAV сохранена';
            }
        } catch (error) {
            feedback.textContent = 'Не удалось сохранить копию. ' + (error.message || error);
        } finally {
            download.disabled = false;
        }
    }, recoveryDeleting);
    download.title = download.ariaLabel = 'Скачать WAV — ' + draftTitle(d);
    download.className = 'icon-button draft-download';
    download.append(appIcon('i-download'));
    actions.append(download, feedback);
}

function renderRecoveryDrafts(revealId) {
    const list = document.getElementById('recoveryDrafts');
    const previousIds = new Set([...list.querySelectorAll('details')].map(e => e.dataset.id));
    const expanded = new Set([...list.querySelectorAll('details[open]')].map(e => e.dataset.id));
    list.replaceChildren();
    for (const d of recoveryDrafts) {
        const card = historyElement('details', 'draft-row');
        card.dataset.id = d.id;
        card.open = expanded.has(d.id) || revealId === d.id || (recoveryDrafts.length === 1 && !previousIds.has(d.id));
        const summary = historyElement('summary', 'draft-summary');
        const seconds = Math.max(0, Math.floor(Number(d.duration_ms || 0) / 1000));
        const duration = Math.floor(seconds/60) + ':' + String(seconds%60).padStart(2,'0');
        const split = ['capture_split','capture_split_recovered'].includes(d.last_error_code);
        const state = ['capture_recovered','capture_split_recovered'].includes(d.last_error_code) && d.state === 'saved'
            ? 'Восстановлено после сбоя' : DRAFT_STATES[d.state] || 'Состояние записи неизвестно';
        summary.append(historyElement('span', 'draft-date', draftTitle(d) + (split && d.last_error_message ? ' · ' + d.last_error_message : '')),
            historyElement('span', 'draft-duration', duration), appIcon('i-chevron-down'),
            historyElement('span', 'draft-state', state));
        card.append(summary);
        if (!split && d.last_error_message && !['audio_missing', 'interrupted', 'transcription_failed'].includes(d.last_error_code)) {
            card.append(historyElement('span', 'draft-info', d.last_error_message));
        }
        if (d.capture_partial) card.append(historyElement('span', 'draft-info', 'Записана только часть разговора.'));
        if (d.system_audio_present === false) card.append(historyElement('span', 'draft-info', 'Системный звук не подтверждён.'));
        if (d.history_id && d.state === 'failed') card.append(historyElement('span', 'draft-info', 'Предыдущий текст сохранён.'));
        const actions = historyElement('div', 'draft-actions');
        const busy = recoveryDeleting || analysisInProgress || Boolean(pendingAudioJob);
        if (d.history_id) actions.append(recoveryButton('Открыть текст', () => void loadAnalysisDetail(d.history_id, true), analysisInProgress || recoveryDeleting));
        if (d.state === 'audio_copy_pending') {
            actions.append(recoveryButton('Сохранить копию аудио', () => retainDraftAudio(d), busy));
        }
        if (retryableDraft(d)) {
            const local = recoveryButton(d.state === 'saved' ? 'Расшифровать локально' : 'Повторить локально',
                () => void retryDraft(d, false), busy);
            local.className = 'btn btn-small draft-local';
            actions.append(local, recoveryButton('В облаке…', () => void retryDraft(d, true), busy));
        }
        if (d.state !== 'audio_missing') appendDraftDownload(actions, d);
        const remove = recoveryButton('', () => void deleteRecoveryDrafts(d), busy || d.state === 'transcribing');
        remove.title = remove.ariaLabel = 'Удалить черновик — ' + draftTitle(d);
        remove.className = 'icon-button draft-remove';
        remove.append(appIcon('i-trash'));
        actions.append(remove);
        card.append(actions); list.append(card);
    }
    const clear = document.getElementById('clearDrafts');
    clear.hidden = recoveryDrafts.length < 2;
    clear.disabled = recoveryDeleting || analysisInProgress || Boolean(pendingAudioJob) || recoveryDrafts.some(d => d.state === 'transcribing');
}

async function loadRecoveryDrafts(revealId) {
    const shelf = document.getElementById('recoveryShelf');
    if (!shelf) return;
    const generation = ++recoveryGeneration;
    clearTimeout(recoveryTimer);
    const status = document.getElementById('recoveryStatus');
    try {
        const response = await fetch(API_BASE_URL + '/api/recording-drafts', {cache:'no-store', signal:requestTimeoutSignal(15000)});
        if (!response.ok) throw new Error();
        const data = await response.json();
        if (!Array.isArray(data.drafts)) throw new Error();
        if (generation !== recoveryGeneration) return;
        recoveryDrafts = data.drafts;
        status.hidden = !data.recovery_failed;
        if (data.recovery_failed) {
            status.textContent = 'Не все записи удалось восстановить или очистить. Проверьте свободное место и перезапустите приложение.';
        }
        shelf.hidden = !recoveryDrafts.length && status.hidden;
        renderRecoveryDrafts(revealId);
        if (recoveryDrafts.some(d => d.state === 'transcribing')) {
            recoveryTimer = setTimeout(() => { void loadRecoveryDrafts(); void loadHistory(); }, 5000);
        }
    } catch {
        if (generation !== recoveryGeneration) return;
        shelf.hidden = status.hidden = false;
        status.textContent = 'Не удалось обновить черновики. Проверьте соединение с локальным сервисом.';
    }
}

function deletionNotice(d) {
    if (!d) return 'Удалить все незавершённые черновики, их локальные копии аудио и непосредственно связанные записи истории (включая отчёты и чат)? Если аудиофайл отсутствует или ожидает сохранения копии, сохранённый текст останется. Отдельно экспортированные файлы не затрагиваются.';
    if (d.state === 'audio_copy_pending') return 'Отказаться от сохранения копии и удалить исходный WAV? Сохранённый текст останется в истории.';
    if (d.state === 'audio_missing') return 'Убрать черновик с отсутствующим аудиофайлом? Сохранённый текст останется в истории.';
    return 'Удалить этот черновик и локальную копию аудио?' + (d.history_id ? ' Связанная запись истории, её текст, отчёт и чат также будут удалены.' : '') + ' Экспортированные файлы останутся.';
}

async function deleteRecoveryDrafts(d) {
    if (recoveryDeleting || analysisInProgress || pendingAudioJob || !canSwitchTranscript()) return;
    if (!window.confirm(deletionNotice(d))) return;
    recoveryDeleting = true;
    const affected = d ? [d] : recoveryDrafts.slice();
    renderRecoveryDrafts();
    try {
        const response = await fetch(API_BASE_URL + '/api/recording-drafts' + (d ? '/' + encodeURIComponent(d.id) : ''), {method:'DELETE',signal:requestTimeoutSignal(30000)});
        if (!response.ok) throw new Error();
        if (affected.some(x => x.id === callRecordingId)) forgetDeletedCapture();
        if (currentAnalysisId && affected.some(x => x.history_id === currentAnalysisId)) {
            // Backend preserves previous text when WAV has disappeared, even between list and delete.
            const id = currentAnalysisId;
            const check = await fetch(API_BASE_URL + '/api/history/' + encodeURIComponent(id));
            if (check.status === 404 && id === currentAnalysisId) {
                historyDetailToken++; currentAnalysisId = currentAnalysis = currentTranscription = null;
                clearChatDraft(); hideResults(); updateChatVisibility(); syncRecentSelection();
            }
        }
    } catch { showError('Не удалось подтвердить удаление. Обновите список черновиков.'); }
    finally { recoveryDeleting = false; await loadRecoveryDrafts(); void loadHistory(); }
}
document.getElementById('refreshDrafts')?.addEventListener('click', () => void loadRecoveryDrafts());
document.getElementById('clearDrafts')?.addEventListener('click', () => void deleteRecoveryDrafts(null));

async function requestSavedReport(id, signal, previous = {}) {
    const template = previous.analysis_type || analysisType.value;
    if (!template) throw new Error('Выберите шаблон отчёта в настройках.');
    const route = await confirmTextDestination('Отправить сохранённый текст расшифровки для создания отчёта? Аудио не отправляется.');
    const response = await fetch(API_BASE_URL + '/api/history/' + encodeURIComponent(id) + '/report', {
        method:'POST', headers:{'Content-Type':'application/json'}, signal,
        body: JSON.stringify({confirmed_text_route:route, analysis_type:template, length_mode:previous.length_mode || lengthMode?.value || 'Medium'}),
    });
    const data = await response.json().catch(() => ({}));
    if (!response.ok || data.history_id !== id || data.report_status !== 'ready') {
        if (route.provider === 'ollama' && response.status === 503 && data.detail) throw new Error(data.detail);
        throw new Error(response.status === 409
            ? 'Отчёт уже запущен или настройки изменились. Откройте запись заново и проверьте выбранное подключение.'
            : 'Не удалось получить отчёт. Проверьте подключение и повторите попытку.');
    }
    return data;
}

function forgetDeletedCapture() {
    // Drop a deleted playback without clearing an unrelated meeting on screen.
    callRecordingId = recordedBlob = null; recordedParticipantCount = null; callRecordingPendingRead = false;
    clearRecordingPlayback(document.getElementById('audioPlayback'));
    callVoice.reset();
    document.getElementById('recordingStatus').textContent = '';
    updatePrimaryActionState();
}
