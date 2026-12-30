let dictationBusy = false;
let callRecordingActive = false;
let dictationRecording = false;
let recordingParticipantCount = DEFAULT_CALL_PARTICIPANTS;
let recordedSpeakerLayout = 'mixed';
let recordedParticipantCount = null;
let callRecordingId = null;

function clearRecordingPlayback(audioPlayback) {
    const url = audioPlayback.getAttribute('src');
    callVoice.pausePlayback();
    audioPlayback.removeAttribute('src');
    audioPlayback.load();
    if (url?.startsWith('blob:')) URL.revokeObjectURL(url);
}

function consumeRecordedAudio(recording) {
    if (recording && recordedBlob === recording) {
        recordedBlob = null;
        recordedParticipantCount = null;
    }
}

async function findStereoPcmData(blob) {
    const header = new DataView(await blob.slice(0, 12).arrayBuffer());
    if (header.byteLength < 12 || header.getUint32(0) !== 0x52494646
        || header.getUint32(8) !== 0x57415645) return null;
    const limit = Math.min(8 + header.getUint32(4, true), blob.size);
    let sampleRate = 0;
    for (let offset = 12; offset + 8 <= limit;) {
        const chunk = new DataView(await blob.slice(offset, offset + 8).arrayBuffer());
        const size = chunk.getUint32(4, true);
        const start = offset + 8;
        const end = Math.min(start + size, limit);
        const kind = chunk.getUint32(0);
        if (kind === 0x666d7420 && end - start >= 16) { // fmt
            const format = new DataView(await blob.slice(start, start + 16).arrayBuffer());
            if (format.getUint16(0, true) !== 1 || format.getUint16(2, true) !== 2
                || format.getUint16(12, true) !== 4 || format.getUint16(14, true) !== 16) return null;
            sampleRate = format.getUint32(4, true);
        } else if (kind === 0x64617461 && sampleRate) { // data
            return { start, end, sampleRate };
        }
        offset = start + size + size % 2;
    }
    return null;
}

// Read the WAV in groups of complete RMS windows to bound working memory.
async function nativeRecordingSignals(blob) {
    const data = await findStereoPcmData(blob);
    if (!data) return null;
    const { start, end, sampleRate } = data;
    const windowBytes = Math.max(1, Math.min(19200, Math.round(sampleRate / 10))) * 4;
    const batchBytes = windowBytes * 100;
    // Channel detection still uses 100 ms windows. The preview needs finer time
    // resolution for short clips and an average, not just the loudest word, for long ones.
    const totalFrames = Math.floor((end - start) / 4);
    if (!totalFrames) return { mic: false, system: false, waveform: [], duration: 0 };
    const waveform = Array(Math.min(256, totalFrames)).fill(0);
    let frame = 0, binStart = 0, bin = 0, energy = 0;
    let binEnd = Math.round(totalFrames / waveform.length);
    let micActive = 0, systemActive = 0, windows = 0;
    for (let offset = start; offset < end; offset += batchBytes) {
        const view = new DataView(await blob.slice(offset, Math.min(offset + batchBytes, end)).arrayBuffer());
        for (let pos = 0; pos + 4 <= view.byteLength;) {
            let mic = 0, system = 0, count = 0;
            const stop = Math.min(pos + windowBytes, view.byteLength);
            for (; pos + 4 <= stop; pos += 4) {
                const left = view.getInt16(pos, true) / 32768, right = view.getInt16(pos + 2, true) / 32768;
                const leftPower = left * left, rightPower = right * right;
                mic += leftPower; system += rightPower; count++;
                energy += leftPower + rightPower;
                if (++frame === binEnd) {
                    waveform[bin++] = Math.sqrt(energy / (2 * (frame - binStart)));
                    energy = 0;
                    binStart = frame;
                    binEnd = Math.round((bin + 1) * totalFrames / waveform.length);
                }
            }
            const micLevel = Math.sqrt(mic / count);
            const systemLevel = Math.sqrt(system / count);
            if (micLevel >= 0.003) micActive++;
            if (systemLevel >= 0.003) systemActive++;
            windows++;
        }
    }
    return {
        mic: windows > 0 && micActive >= Math.min(windows, 2),
        system: windows > 0 && systemActive >= Math.min(windows, 2),
        waveform, duration: totalFrames / sampleRate,
    };
}

async function fetchRecordedAudio(id) {
    const response = await fetch(`${API_BASE_URL}/api/recording/${encodeURIComponent(id)}`, {
        signal: requestTimeoutSignal(300_000),
    });
    if (!response.ok) throw new Error('Не удалось получить аудио из локального сервиса.');
    return response.blob();
}

let systemCaptureAvailable = false;

function showSystemAudioState(active, paused = false) {
    document.getElementById('systemAudioAvailability').textContent = active === undefined
        ? (systemCaptureAvailable ? 'Системный звук доступен' : 'Системный звук недоступен')
        : paused
            ? (active ? 'Микрофон и системный звук на паузе' : 'Микрофон на паузе')
            : (active ? 'Системный звук записывается' : 'Записывается только микрофон');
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
let callRecordingProfile = null;
let callRecordingWarning = '';

async function toggleCallRecording() {
    const btn = document.getElementById('callRecordBtn');
    const status = document.getElementById('recordingStatus');
    if (btn.disabled || dictationBusy || callVoice.changing) return;
    if (callVoice.reviewing) return callVoice.togglePlayback();
    btn.disabled = true;
    try {
        if (!callRecordingActive && !callRecordingPendingRead) {
            if (dictationRecording) throw new Error('Сначала завершите диктовку.');
            const participantCount = getCallParticipantCount();
            updatePrimaryActionState();
            const capture = await window.__openSpeekInvoke('start_recording', {
                mode: 'meeting', device: selectedMicrophone(), participantCount,
            });
            recordedBlob = null;
            callRecordingId = null;
            callRecordingProfile = null;
            recordedParticipantCount = null;
            recordingParticipantCount = participantCount;
            clearRecordingPlayback(document.getElementById('audioPlayback'));
            document.getElementById('nativeDictationStatus').textContent = '';
            callRecordingActive = true;
            if (typeof meetingLibrary !== "undefined") meetingLibrary.callFolder = meetingLibrary.folder;
            status.textContent = '';
            callVoice.start(capture.system_capture);
            updatePrimaryActionState();
        } else {
            if (!callRecordingPendingRead) {
                const stopped = await window.__openSpeekInvoke('stop_recording');
                callRecordingId = stopped?.recording_id;
                callRecordingProfile = stopped || null;
                callRecordingWarning = stopped?.partial ? ' Часть аудио не записалась.' : '';
                if (stopped?.part_count > 1) callRecordingWarning += ' Запись сохранена в ' + stopped.part_count + ' частях. Здесь открыта первая; остальные доступны в черновиках.';
                callRecordingActive = false;
                callVoice.finish();
                showSystemAudioState();
                callRecordingPendingRead = true;
                void loadRecoveryDrafts();
                const parts = stopped?.part_ids?.length ? stopped.part_ids : [callRecordingId];
                let failures = 0;
                for (const recordingId of parts) {
                    try { await window.__openSpeekInvoke('archive_recording', { recordingId }); }
                    catch { failures++; }
                }
                if (failures) callRecordingWarning += ' Не удалось сохранить ' + failures + ' коп. в папку. Исходные записи доступны в черновиках.';
            }
            const audio = await fetchRecordedAudio(callRecordingId);
            if (audio.size < MIN_RECORDING_BYTES) {
                callRecordingPendingRead = false;
                throw new Error('Запись слишком короткая.');
            }
            const signal = await nativeRecordingSignals(audio);
            recordedBlob = audio;
            // Match the native capture's persisted layout so a retry after restarting
            // keeps the same participant/channel hints. Old native responses can use
            // the existing waveform probe as a fallback.
            const nativeChannels = callRecordingProfile?.capture_channels;
            const nativeSystem = callRecordingProfile?.system_audio_present;
            const useSeparateChannels = typeof nativeChannels === 'number' && typeof nativeSystem === 'boolean'
                ? nativeChannels >= 2 && (nativeSystem || recordingParticipantCount >= 3)
                : signal && (signal.system || recordingParticipantCount >= 3);
            recordedSpeakerLayout = useSeparateChannels ? 'rm_left_employee_right' : 'mixed';
            recordedParticipantCount = recordingParticipantCount;
            const playback = document.getElementById('audioPlayback');
            playback.src = URL.createObjectURL(recordedBlob);
            callRecordingPendingRead = false;
            callVoice.review(signal?.waveform, signal?.duration);
            updatePrimaryActionState();
            const channelWarning = !signal?.system ? 'Системный звук не подтверждён.' : !signal.mic ? 'Сигнал микрофона не подтверждён.' : '';
            status.textContent = (channelWarning + callRecordingWarning).trim();
        }
    } catch (error) {
        if (callRecordingActive) {
            // A rejected stop request may leave the recorder running.
            callRecordingActive = await window.__openSpeekInvoke('call_recording_status').then(
                () => true,
                () => false,
            );
        }
        if (!callRecordingActive) {
            callVoice.reset(callRecordingPendingRead);
            showSystemAudioState();
        }
        status.textContent = `Ошибка записи: ${error.message || error}`;
    } finally {
        btn.disabled = false;
        updatePrimaryActionState();
    }
}

async function toggleNativeDictation(preparePaste = true) {
    if (dictationBusy || document.getElementById('callRecordBtn').disabled) return;
    dictationBusy = true;
    const localButton = document.getElementById('dictationBtn');
    if (localButton) localButton.disabled = true;
    const status = document.getElementById('nativeDictationStatus');
    let recordingId;
    try {
        if (!dictationRecording) {
            if (callRecordingActive || callRecordingPendingRead) throw new Error('Сначала завершите получение записи звонка.');
            if (preparePaste) await window.__openSpeekInvoke('prepare_dictation_paste');
            await window.__openSpeekInvoke('start_recording', { mode: 'dictation', device: selectedMicrophone() });
            dictationRecording = true; status.textContent = 'Идёт диктовка';
            const button = document.getElementById('dictationBtn');
            if (button) button.textContent = 'Завершить диктовку';
        } else {
            const stopped = await window.__openSpeekInvoke('stop_recording');
            recordingId = stopped.recording_id;
            dictationRecording = false; status.textContent = 'Расшифровка…';
            const body = new FormData();
            body.append('transcription_mode', 'local');
            body.append('source_kind', 'dictation');
            body.append('cleanup_transcript', 'false');
            body.append('transcribe_only', 'true');
            const signal = requestTimeoutSignal(180_000);
            const jobId = await submitAudioJob(body, recordingId, signal);
            const result = await pollAudioJob(jobId, signal);
            if (!result.transcription?.trim()) throw new Error('Речь не распознана');
            status.textContent = 'Диктовка скопирована в буфер обмена';
            await window.__openSpeekInvoke('complete_dictation', {text: result.transcription.trim()});
        }
    } catch (error) { await window.__openSpeekInvoke('cancel_dictation_paste').catch(() => {}); dictationRecording = false; status.textContent = `Ошибка диктовки: ${error.message || error}`; }
    finally {
        if (recordingId) {
            await window.__openSpeekInvoke('discard_recording', { recordingId })
                .catch(error => console.warn('Dictation cleanup failed:', error));
        }
        dictationBusy = false;
        const button = document.getElementById('dictationBtn');
        if (button) { button.textContent = dictationRecording ? 'Завершить диктовку' : 'Диктовка'; button.disabled = false; }
    }
}
document.addEventListener('native-dictation-toggle', () => void toggleNativeDictation());
