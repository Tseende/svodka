const MICROPHONE_PREFERENCE_KEY = 'openspeek.microphone';
const CLOUD_TRANSCRIPTION_CONSENT_KEY = 'openspeek.cloudTranscriptionConsent';

function hasCloudTranscriptionConsent() {
    try {
        return localStorage.getItem(CLOUD_TRANSCRIPTION_CONSENT_KEY) === 'accepted';
    } catch (_) {
        return false;
    }
}

function ensureCloudTranscriptionConsent() {
    if (hasCloudTranscriptionConsent()) {
        return true;
    }

    const accepted = window.confirm(
        'Для облачной расшифровки аудио отправляется в OpenRouter. Продолжить?'
    );
    if (accepted) {
        try {
            localStorage.setItem(CLOUD_TRANSCRIPTION_CONSENT_KEY, 'accepted');
        } catch (_) {}
    }
    return accepted;
}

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
    document.getElementById('analysisActions').hidden = currentInputMode === 'record'
        && !recordedBlob && !callRecordingId && !callRecordingPendingRead && !analysisInProgress;
    analyzeBtn.disabled = busy || !analysisType.value;
    clearBtn.disabled = callRecordingActive;
    callParticipants.disabled = transcriptInProgress() || callRecordingPendingRead || Boolean(recordedBlob);
    document.getElementById('cleanupNotice').hidden = !audioMode || !cleanupEnabled();
    transcribeOnlyBtn.hidden = !audioMode;
    transcribeOnlyBtn.disabled = busy;
}
