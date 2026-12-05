let audioDiagnosticInProgress = false;
let callRecordingActive = false;
let dictationRecording = false;
let recordingParticipantCount = 2;
let recordedSpeakerLayout = 'mixed';
let recordedParticipantCount = null;

function setCallRecordButton(button, state = 'ready') {
    const [icon, label] = state === 'recording'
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

// Inspect PCM in short windows without duplicating the recording in memory.
function nativeRecordingSignals(bytes) {
    const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    if (view.byteLength < 44 || view.getUint16(22, true) !== 2 || view.getUint16(34, true) !== 16) return null;
    let offset = 12;
    while (offset + 8 <= view.byteLength) {
        const name = String.fromCharCode(...bytes.subarray(offset, offset + 4));
        const size = view.getUint32(offset + 4, true);
        if (name === 'data') {
            const end = Math.min(offset + 8 + size, view.byteLength);
            let micActive = 0, systemActive = 0, windows = 0;
            let micPeak = 0, systemPeak = 0;
            for (let pos = offset + 8; pos + 4 <= end;) {
                let mic = 0, system = 0, count = 0;
                const stop = Math.min(pos + 4800 * 4, end);
                for (; pos + 4 <= stop; pos += 4) {
                    const left = view.getInt16(pos, true) / 32768, right = view.getInt16(pos + 2, true) / 32768;
                    mic += left * left; system += right * right; count++;
                    micPeak = Math.max(micPeak, Math.abs(left));
                    systemPeak = Math.max(systemPeak, Math.abs(right));
                }
                if (!count) break;
                if (Math.sqrt(mic / count) >= 0.003) micActive++;
                if (Math.sqrt(system / count) >= 0.012) systemActive++;
                windows++;
            }
            return { mic: windows > 0 && micActive / windows >= 0.1, system: windows > 0 && systemActive / windows >= 0.18, micPeak, systemPeak };
        }
        offset += 8 + size + (size % 2);
    }
    return null;
}
async function refreshAudioDeviceLists() {
    const devices = await window.__openSpeekInvoke('audio_devices');
    const select = document.getElementById('microphoneSelect');
    const saved = loadMicrophonePreference();
    const old = select.value !== 'default' ? select.value : (saved?.micDeviceId || 'default');
    select.replaceChildren(new Option('Микрофон по умолчанию', 'default'));
    for (const name of devices.inputs) select.add(new Option(name, name));
    if ([...select.options].some(option => option.value === old)) select.value = old;
    const system = document.getElementById('systemAudioSelect');
    system.replaceChildren(new Option(devices.system_capture ? 'Системный звук' : 'Недоступен', devices.system_capture ? 'system' : 'none'));
    document.getElementById('recordingStatus').textContent = devices.system_capture ? 'Готов к записи' : 'Системный звук недоступен';
}

async function runAudioDiagnostic() {
    const check = document.getElementById('checkAudioBtn');
    const call = document.getElementById('callRecordBtn');
    const dictation = document.getElementById('nativeDictationBtn');
    const status = document.getElementById('recordingStatus');
    if (audioDiagnosticInProgress || callRecordingActive || dictationRecording || call.disabled || dictation.disabled) {
        status.textContent = 'Сначала завершите текущую запись или диктовку.';
        return;
    }
    audioDiagnosticInProgress = true;
    check.disabled = call.disabled = dictation.disabled = true;
    let started = false;
    try {
        const device = document.getElementById('microphoneSelect').value;
        status.textContent = 'Проверка звука: говорите в микрофон и включите системный звук в течение 5 секунд…';
        await window.__openSpeekInvoke('start_recording', {mode: 'meeting', device: device === 'default' ? null : device});
        started = true;
        await new Promise(resolve => setTimeout(resolve, 5000));
        await window.__openSpeekInvoke('stop_recording');
        started = false;
        const bytes = await window.__openSpeekInvoke('read_recording');
        const signal = nativeRecordingSignals(new Uint8Array(bytes));
        if (!signal) throw new Error('Не удалось прочитать результат проверки.');
        const describeLevel = (detected, peak) => {
            const level = peak > 0 ? `, пик ${Math.round(20 * Math.log10(peak))} dBFS` : '';
            return `${detected ? 'сигнал обнаружен' : peak > 0 ? 'слабый или короткий сигнал' : 'сигнал не обнаружен'}${level}`;
        };
        status.textContent = `Микрофон: ${describeLevel(signal.mic, signal.micPeak)}. Системный звук: ${describeLevel(signal.system, signal.systemPeak)}.`;
    } catch (error) {
        status.textContent = `Не удалось проверить звук: ${error.message || error}`;
    } finally {
        if (started) await window.__openSpeekInvoke('stop_recording').catch(() => {});
        await window.__openSpeekInvoke('discard_recording').catch(() => {});
        audioDiagnosticInProgress = false;
        check.disabled = call.disabled = dictation.disabled = false;
    }
}

async function toggleCallRecording() {
    const btn = document.getElementById('callRecordBtn');
    const status = document.getElementById('recordingStatus');
    if (btn.disabled || audioDiagnosticInProgress || document.getElementById('nativeDictationBtn').disabled) return;
    btn.disabled = true;
    try {
        if (!callRecordingActive) {
            if (dictationRecording) throw new Error('Сначала завершите диктовку.');
            const device = document.getElementById('microphoneSelect').value;
            await window.__openSpeekInvoke('start_recording', { mode: 'meeting', device: device === 'default' ? null : device });
            recordedBlob = null;
            recordedParticipantCount = null;
            recordingParticipantCount = readCallParticipantCount();
            clearRecordingPlayback(document.getElementById('audioPlayback'));
            document.getElementById('nativeDictationStatus').textContent = '';
            callRecordingActive = true;
            setCallRecordButton(btn, 'recording'); status.textContent = 'Идёт запись';
            updatePrimaryActionState();
        } else {
            await window.__openSpeekInvoke('stop_recording');
            let archiveWarning = '';
            try { await window.__openSpeekInvoke('archive_recording'); } catch (error) { archiveWarning = ` Не удалось сохранить копию: ${error.message || error}`; }
            const bytes = await window.__openSpeekInvoke('read_recording');
            const samples = new Uint8Array(bytes);
            const signal = nativeRecordingSignals(samples);
            if (samples.byteLength < MIN_RECORDING_BYTES) throw new Error('Запись слишком короткая.');
            recordedBlob = new Blob([samples], { type: 'audio/wav' });
            const useSeparateChannels = signal && (signal.system || recordingParticipantCount >= 3);
            recordedSpeakerLayout = useSeparateChannels ? 'rm_left_employee_right' : 'mixed';
            recordedParticipantCount = recordingParticipantCount;
            const playback = document.getElementById('audioPlayback');
            playback.src = URL.createObjectURL(recordedBlob); playback.style.display = '';
            callRecordingActive = false; setCallRecordButton(btn);
            updatePrimaryActionState();
            const channelWarning = !signal?.system ? ' Системный звук не подтверждён.' : !signal.mic ? ' Сигнал микрофона не подтверждён.' : '';
            status.textContent = 'Запись звонка готова.' + channelWarning + archiveWarning;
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
        callRecordingActive = false; setCallRecordButton(btn);
        recordedParticipantCount = null;
        status.textContent = `Ошибка записи: ${error.message || error}`;
        updatePrimaryActionState();
    } finally { btn.disabled = false; }
}

async function toggleNativeDictation(fromShortcut = false) {
    const btn = document.getElementById('nativeDictationBtn'); if (btn.disabled || audioDiagnosticInProgress || document.getElementById('callRecordBtn').disabled) return; btn.disabled = true;
    const status = document.getElementById('nativeDictationStatus');
    try {
        if (!dictationRecording) {
            if (callRecordingActive) throw new Error('Сначала завершите запись звонка.');
            const device = document.getElementById('microphoneSelect').value;
            if (!fromShortcut) await window.__openSpeekInvoke('prepare_dictation_paste');
            await window.__openSpeekInvoke('start_recording', { mode: 'dictation', device: device === 'default' ? null : device });
            dictationRecording = true; btn.textContent = 'Остановить диктовку'; status.textContent = 'Идёт диктовка';
        } else {
            await window.__openSpeekInvoke('stop_recording');
            const bytes = await window.__openSpeekInvoke('read_recording');
            dictationRecording = false; btn.textContent = 'Начать диктовку'; status.textContent = 'Расшифровка…';
            const body = new FormData(); body.append('file', new Blob([new Uint8Array(bytes)], {type:'audio/wav'}), 'dictation.wav');
            body.append('transcription_mode', 'local'); body.append('transcribe_only', 'true');
            const result = await submitAudioJob(body);
            if (!result.transcription?.trim()) throw new Error('Речь не распознана');
            status.textContent = 'Диктовка скопирована в буфер обмена';
            await window.__openSpeekInvoke('complete_dictation', {text: result.transcription.trim()});
        }
    } catch (error) { await window.__openSpeekInvoke('cancel_dictation_paste').catch(() => {}); dictationRecording = false; btn.textContent = 'Начать диктовку'; status.textContent = `Ошибка диктовки: ${error.message || error}`; }
    finally { btn.disabled = false; }
}
document.getElementById('nativeDictationBtn').addEventListener('click', () => void toggleNativeDictation(false));
document.addEventListener('native-dictation-toggle', () => void toggleNativeDictation(true));
