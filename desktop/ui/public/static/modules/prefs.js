const MICROPHONE_PREFERENCE_KEY = 'openspeek.microphone';

function loadMicrophonePreference() {
    try {
        return JSON.parse(localStorage.getItem(MICROPHONE_PREFERENCE_KEY) || 'null');
    } catch (error) {
        console.warn('Failed to read microphone preference:', error);
        return null;
    }
}

function saveMicrophonePreference(microphoneSelect) {
    const micDeviceId = microphoneSelect.value || 'default';
    const micDeviceLabel = micDeviceId === 'default' ? '' : getSelectLabel(microphoneSelect, micDeviceId) || '';
    try {
        localStorage.setItem(MICROPHONE_PREFERENCE_KEY, JSON.stringify({ micDeviceId, micDeviceLabel }));
    } catch (error) {
        console.warn('Failed to save microphone preference:', error);
    }
}

function updateServiceStatus(text) {
    if (serviceStatus) {
        serviceStatus.textContent = text;
    }
}

function cleanupEnabled() {
    return localStorage.getItem(CALL_CLEANUP_STORAGE_KEY) === 'true';
}

let processingRouteSettings = null;
let routeGeneration = 0;
async function refreshProcessingRoute() {
    const generation = ++routeGeneration;
    processingRouteSettings = null;
    updatePrimaryActionState();
    try {
        const settings = await requestSettings();
        if (generation !== routeGeneration) return;
        processingRouteSettings = settings;
    } catch {
        if (generation !== routeGeneration) return;
        processingRouteSettings = null;
    }
    updatePrimaryActionState();
}

function routeLabel(route) {
    if (!route?.provider || !route.model) return 'не настроена';
    return route.provider === 'ollama'
        ? 'локально · ' + route.model
        : [route.provider, route.upstream, route.model].filter(Boolean).join(' → ');
}

function renderProcessingRoute(audioMode) {
    const hint = document.getElementById('processingRoute');
    if (!hint) return;
    const label = document.getElementById('analyzeLabel');
    label.textContent = audioMode ? 'Расшифровать и подвести итоги' : 'Подвести итоги';
    const settings = processingRouteSettings;
    const audio = transcriptionModeSelect.value === CLOUD_TRANSCRIPTION_MODE
        ? 'облако · ' + routeLabel(settings?.cloud_audio_route)
        : 'на устройстве' + (settings ? ' · ' + (settings.local_asr === 'tinyasr' ? 'TinyASR' : 'GigaAM') : '');
    const text = settings ? routeLabel(settings.analysis_route) : 'проверяется при запуске';
    hint.textContent = (audioMode ? 'Аудио: ' + audio + '. ' : '') +
        'Модель для итогов' + (audioMode && cleanupEnabled() ? ' и правки' : '') + ': ' + text + '.';
}

function updatePrimaryActionState() {
    if (!analyzeBtn) {
        return;
    }

    let enabled = false;

    if (currentInputMode === 'text') {
        enabled = textInput.value.trim().length > 0;
    } else if (currentInputMode === 'upload') {
        enabled = Boolean(selectedUploadFile);
    } else if (currentInputMode === 'record') {
        enabled = Boolean(recordedBlob);
    }

    const audioMode = currentInputMode !== 'text'
        && !(currentInputMode === 'upload' && isTextFile(selectedUploadFile));
    const busy = !enabled || callRecordingActive || analysisInProgress || (audioMode && Boolean(pendingAudioJob));
    const resumeButton = document.getElementById('resumeAudioJobBtn');
    resumeButton.hidden = !pendingAudioJob || analysisInProgress;
    resumeButton.disabled = transcriptInProgress();
    const recordingPending = currentInputMode === 'record' && (callRecordingId || callRecordingPendingRead);
    document.getElementById('analysisActions').hidden = !enabled && !recordingPending && !analysisInProgress && !pendingAudioJob;
    analyzeBtn.disabled = busy || !analysisType.value;
    clearBtn.disabled = callRecordingActive;
    callParticipants.disabled = transcriptInProgress() || callRecordingPendingRead || Boolean(recordedBlob);
    document.getElementById('cleanupNotice').hidden = !audioMode || !cleanupEnabled();
    transcribeOnlyBtn.hidden = !audioMode;
    transcribeOnlyBtn.disabled = busy;
    const corrected = document.getElementById('correctedTranscriptBtn');
    if (corrected) {
        corrected.hidden = !audioMode || !cleanupEnabled();
        corrected.disabled = busy;
    }
    if (document.getElementById('processingRoute')) renderProcessingRoute(audioMode);
    const dictation = document.getElementById('dictationBtn');
    if (dictation) dictation.disabled = callRecordingActive || callRecordingPendingRead || analysisInProgress || dictationBusy;
    if (typeof importQueue !== 'undefined') {
        if (currentInputMode === 'upload' && importQueue.finished) {
            analyzeBtn.disabled = transcribeOnlyBtn.disabled = true;
            if (corrected) corrected.disabled = true;
        }
        clearBtn.disabled ||= importQueue.running;
        audioBrowseBtn.disabled = importQueue.running;
        inputTabs.forEach(tab => tab.disabled = importQueue.running);
        document.getElementById('folderScope').disabled = analysisInProgress || callRecordingActive;
        document.getElementById('newFolder').disabled = analysisInProgress || callRecordingActive;
        const folderActions = document.getElementById('folderActions');
        if (folderActions) folderActions.disabled = analysisInProgress || callRecordingActive;
    }
}
