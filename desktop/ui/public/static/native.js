let dictationBusy = false;
let callRecordingActive = false;
let dictationRecording = false;
let recordingParticipantCount = 2;
let recordedSpeakerLayout = 'mixed';
let recordedParticipantCount = null;
let callRecordingId = null;

function setCallRecordButton(button, state = 'ready') {
    const [icon, label] = state === 'retry'
        ? ['i-player-record', 'Получить запись повторно']
        : state === 'recording'
        ? ['i-player-stop', 'Остановить запись']
        : ['i-player-record', 'Начать запись звонка'];
    button.innerHTML = `<svg class="icon" aria-hidden="true"><use href="#${icon}"></use></svg><span>${label}</span>`;
}

function clearRecordingPlayback(audioPlayback) {
    const url = audioPlayback.getAttribute('src');
    audioPlayback.removeAttribute('src');
    audioPlayback.style.display = 'none';
    if (url?.startsWith('blob:')) URL.revokeObjectURL(url);
}

function consumeRecordedAudio(recording) {
    if (recording && recordedBlob === recording) {
        recordedBlob = null;
        recordedParticipantCount = null;
    }
}

// Read the WAV in groups of complete RMS windows to bound working memory.
async function nativeRecordingSignals(blob) {
    const header = new DataView(await blob.slice(0, 44).arrayBuffer());
    if (header.byteLength < 44 || header.getUint32(36) !== 0x64617461
        || header.getUint16(22, true) !== 2 || header.getUint16(34, true) !== 16) return null;
    const end = Math.min(44 + header.getUint32(40, true), blob.size);
    const windowBytes = 4800 * 4;
    const batchBytes = windowBytes * 100;
    let micActive = 0, systemActive = 0, windows = 0;
    for (let offset = 44; offset < end; offset += batchBytes) {
        const view = new DataView(await blob.slice(offset, Math.min(offset + batchBytes, end)).arrayBuffer());
        for (let pos = 0; pos + 4 <= view.byteLength;) {
            let mic = 0, system = 0, count = 0;
            const stop = Math.min(pos + windowBytes, view.byteLength);
            for (; pos + 4 <= stop; pos += 4) {
                const left = view.getInt16(pos, true) / 32768, right = view.getInt16(pos + 2, true) / 32768;
                mic += left * left; system += right * right; count++;
            }
            if (Math.sqrt(mic / count) >= 0.003) micActive++;
            if (Math.sqrt(system / count) >= 0.003) systemActive++;
            windows++;
        }
    }
    return { mic: windows > 0 && micActive >= Math.min(windows, 2), system: windows > 0 && systemActive >= Math.min(windows, 2) };
}

async function fetchRecordedAudio(id) {
    const response = await fetch(`${API_BASE_URL}/api/recording/${encodeURIComponent(id)}`, {
        signal: requestTimeoutSignal(300_000),
    });
    if (!response.ok) throw new Error('Не удалось получить аудио из локального сервиса.');
    return response.blob();
}

let systemCaptureAvailable = false;

function showSystemAudioState(active) {
    document.getElementById('systemAudioAvailability').textContent = active === undefined
        ? (systemCaptureAvailable ? 'Готов к записи' : 'Недоступен')
        : (active ? 'Записывается' : 'Только микрофон');
}

async function refreshAudioDeviceLists() {
    const devices = await window.__openSpeekInvoke('audio_devices');
    const microphone = document.getElementById('microphoneSelect');
    microphone.replaceChildren(new Option('Микрофон по умолчанию', 'default'));
    for (const name of devices.inputs) microphone.add(new Option(name, name));
    syncSavedMicrophone();

    systemCaptureAvailable = devices.system_capture;
    if (!callRecordingActive) showSystemAudioState();

}

function syncSavedMicrophone() {
    const microphone = document.getElementById('microphoneSelect');
    const saved = loadMicrophonePreference()?.micDeviceId;
    microphone.value = Array.from(microphone.options).some(option => option.value === saved)
        ? saved : 'default';
    renderCustomSelectOptions(microphone);
}

function selectedMicrophone() {
    const device = document.getElementById('microphoneSelect').value;
    return device === 'default' ? null : device;
}

let callRecordingPendingRead = false;
let callRecordingWarning = '';

async function toggleCallRecording() {
    const btn = document.getElementById('callRecordBtn');
    const status = document.getElementById('recordingStatus');
    if (btn.disabled || dictationBusy) return;
    btn.disabled = true;
    try {
        if (!callRecordingActive && !callRecordingPendingRead) {
            if (dictationRecording) throw new Error('Сначала завершите диктовку.');
            const capture = await window.__openSpeekInvoke('start_recording', { mode: 'meeting', device: selectedMicrophone() });
            showSystemAudioState(capture.system_capture);
            recordedBlob = null;
            callRecordingId = null;
            recordedParticipantCount = null;
            recordingParticipantCount = loadCallParticipantCount();
            clearRecordingPlayback(document.getElementById('audioPlayback'));
            document.getElementById('nativeDictationStatus').textContent = '';
            callRecordingActive = true;
            setCallRecordButton(btn, 'recording'); status.textContent = 'Идёт запись';
            updatePrimaryActionState();
        } else {
            if (!callRecordingPendingRead) {
                const stopped = await window.__openSpeekInvoke('stop_recording');
                callRecordingId = stopped?.recording_id;
                callRecordingWarning = stopped?.partial ? ' Часть аудио не записалась.' : '';
                callRecordingActive = false;
                showSystemAudioState();
                callRecordingPendingRead = true;
                try { await window.__openSpeekInvoke('archive_recording', { recordingId: callRecordingId }); } catch (error) { callRecordingWarning += ` Не удалось сохранить копию: ${error.message || error}`; }
            }
            const audio = await fetchRecordedAudio(callRecordingId);
            if (audio.size < MIN_RECORDING_BYTES) {
                callRecordingPendingRead = false;
                throw new Error('Запись слишком короткая.');
            }
            const signal = await nativeRecordingSignals(audio);
            recordedBlob = audio;
            const useSeparateChannels = signal && (signal.system || recordingParticipantCount >= 3);
            recordedSpeakerLayout = useSeparateChannels ? 'rm_left_employee_right' : 'mixed';
            recordedParticipantCount = recordingParticipantCount;
            const playback = document.getElementById('audioPlayback');
            playback.src = URL.createObjectURL(recordedBlob); playback.style.display = '';
            callRecordingPendingRead = false;
            setCallRecordButton(btn);
            updatePrimaryActionState();
            const channelWarning = !signal?.system ? ' Системный звук не подтверждён.' : !signal.mic ? ' Сигнал микрофона не подтверждён.' : '';
            status.textContent = 'Запись звонка готова.' + channelWarning + callRecordingWarning;
            if (!analysisInProgress) {
                if (transcriptionModeSelect.value === LOCAL_TRANSCRIPTION_MODE) {
                    void startAnalysis(true, 'record');
                } else if (signal?.mic && signal.system && hasCloudTranscriptionConsent()) {
                    void startAnalysis(false, 'record');
                } else {
                    status.textContent += ' Для облачной обработки запустите анализ вручную.';
                }
            }
        }
    } catch (error) {
        callRecordingActive = false;
        setCallRecordButton(btn, callRecordingPendingRead ? 'retry' : 'ready');
        recordedParticipantCount = null;
        status.textContent = `Ошибка записи: ${error.message || error}`;
        updatePrimaryActionState();
    } finally { btn.disabled = false; }
}

async function toggleNativeDictation() {
    if (dictationBusy || document.getElementById('callRecordBtn').disabled) return;
    dictationBusy = true;
    const status = document.getElementById('nativeDictationStatus');
    try {
        if (!dictationRecording) {
            if (callRecordingActive || callRecordingPendingRead) throw new Error('Сначала завершите получение записи звонка.');
            await window.__openSpeekInvoke('prepare_dictation_paste');
            await window.__openSpeekInvoke('start_recording', { mode: 'dictation', device: selectedMicrophone() });
            dictationRecording = true; status.textContent = 'Идёт диктовка';
        } else {
            const stopped = await window.__openSpeekInvoke('stop_recording');
            dictationRecording = false; status.textContent = 'Расшифровка…';
            const body = new FormData();
            body.append('transcription_mode', 'local');
            body.append('source_kind', 'dictation');
            body.append('transcribe_only', 'true');
            const result = await submitAudioJob(body, null, requestTimeoutSignal(180_000), stopped.recording_id);
            if (!result.transcription?.trim()) throw new Error('Речь не распознана');
            status.textContent = 'Диктовка скопирована в буфер обмена';
            await window.__openSpeekInvoke('complete_dictation', {text: result.transcription.trim()});
            await window.__openSpeekInvoke('discard_recording', { recordingId: stopped.recording_id })
                .catch(error => console.warn('Dictation cleanup failed:', error));
        }
    } catch (error) { await window.__openSpeekInvoke('cancel_dictation_paste').catch(() => {}); dictationRecording = false; status.textContent = `Ошибка диктовки: ${error.message || error}`; }
    finally { dictationBusy = false; }
}
document.addEventListener('native-dictation-toggle', () => void toggleNativeDictation());
