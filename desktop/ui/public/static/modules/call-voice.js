// Waveform motion adapted from Kokonut UI's AI Voice (MIT).
const callVoice = (() => {
    const panel = document.getElementById('callCapturePanel');
    const caption = document.getElementById('callCaptureCaption');
    const timer = document.getElementById('callCaptureTimer');
    const playhead = panel.querySelector('.review-playhead');
    const ring = panel.querySelector('.call-voice-ring');
    const pause = document.getElementById('callPauseBtn');
    const control = document.getElementById('callRecordBtn');
    const audio = document.getElementById('audioPlayback');
    const feedback = document.getElementById('recordingStatus');
    const reducedMotion = matchMedia('(prefers-reduced-motion: reduce)');
    const ribbon = createVoiceRibbon(panel, reducedMotion);
    const sampleMs = 70;
    let session = null;
    let changing = false;
    let pollTimer = null;
    let playbackFrame = null;
    let playbackRequest = null;
    let reviewDuration = 0;

    function setControl(face, label) {
        control.dataset.face = face;
        control.setAttribute('aria-label', label);
        control.title = label;
    }

    function updateWaveform() {
        const level = session && !session.paused ? Math.max(0, Math.min(1, session.level || 0)) : 0;
        ribbon.setLevel(level);
        ring.style.opacity = !level || reducedMotion.matches ? '0' : String(0.35 + level * 0.6);
        ring.style.transform = reducedMotion.matches ? '' : `scale(${1 + level * 0.18})`;
    }

    function showElapsed(ms) {
        const seconds = Math.floor(ms / 1000);
        const text = [Math.floor(seconds / 3600), Math.floor(seconds / 60) % 60, seconds % 60]
            .map(value => String(value).padStart(2, '0')).join(':');
        if (timer.textContent !== text) timer.textContent = text;
    }

    function updatePlayhead() {
        const duration = Number.isFinite(audio.duration) && audio.duration > 0 ? audio.duration : reviewDuration;
        const progress = duration ? Math.min(1, audio.currentTime / duration) : 0;
        playhead.hidden = progress <= 0 || audio.ended;
        playhead.style.width = `${100 * progress}%`;
        const position = audio.paused && audio.currentTime === 0 ? duration : audio.currentTime;
        showElapsed(position * 1000);
    }

    function animatePlayback() {
        updatePlayhead();
        playbackFrame = requestAnimationFrame(animatePlayback);
    }

    function syncPlayback() {
        if (playbackFrame !== null) cancelAnimationFrame(playbackFrame);
        playbackFrame = null;
        if (panel.dataset.mode !== 'review') return;
        const playing = !audio.paused && !audio.ended;
        setControl(playing ? 'pause' : 'play', playing ? 'Приостановить воспроизведение' : 'Прослушать запись');
        updatePlayhead();
        if (playing && !reducedMotion.matches) playbackFrame = requestAnimationFrame(animatePlayback);
    }

    async function poll(current) {
        const revision = current.revision;
        try {
            const status = await window.__openSpeekInvoke('call_recording_status');
            if (session === current && current.revision === revision) {
                showElapsed(status.elapsed_ms);
                current.level = status.level;
                if (!changing && current.paused !== status.paused) {
                    current.paused = status.paused;
                    feedback.textContent = '';
                    renderState();
                } else updateWaveform();
            }
        } catch {
            if (session === current && current.revision === revision) {
                current.level = 0;
                updateWaveform();
            }
        } finally {
            if (session === current) pollTimer = setTimeout(() => void poll(current), sampleMs);
        }
    }

    function renderState() {
        panel.dataset.paused = String(session.paused);
        caption.textContent = session.paused ? 'На паузе' : 'Идёт запись';
        pause.querySelector('span').textContent = session.paused ? 'Продолжить' : 'Пауза';
        pause.querySelector('use').setAttribute('href', session.paused ? '#i-player-play' : '#i-player-pause');
        showSystemAudioState(session.systemAudio, session.paused);
        updateWaveform();
    }

    pause.addEventListener('click', async () => {
        if (!session || changing || control.disabled) return;
        const current = session;
        changing = true;
        try {
            const result = await window.__openSpeekInvoke('set_call_recording_paused', { paused: !current.paused });
            if (session !== current) return;
            current.revision += 1;
            current.paused = result.paused;
            current.level = result.level;
            showElapsed(result.elapsed_ms);
            feedback.textContent = '';
            renderState();
        } catch (error) {
            feedback.textContent = `Не удалось изменить состояние записи: ${error.message || error}`;
        } finally {
            changing = false;
        }
    });
    reducedMotion.addEventListener('change', updateWaveform);
    reducedMotion.addEventListener('change', syncPlayback);
    for (const event of ['playing', 'pause', 'ended', 'loadedmetadata']) audio.addEventListener(event, syncPlayback);
    audio.addEventListener('timeupdate', () => {
        if (panel.dataset.mode === 'review') updatePlayhead();
    });

    function stopCapture() {
        session = null;
        clearTimeout(pollTimer);
        updateWaveform();
        playhead.hidden = true;
        pause.hidden = true;
        delete panel.dataset.paused;
    }

    return {
        get changing() { return changing; },
        get reviewing() { return panel.dataset.mode === 'review'; },
        start(systemAudio) {
            session = { systemAudio, paused: false, level: 0, revision: 0 };
            ribbon.setReview(null);
            playhead.hidden = true;
            showElapsed(0);
            panel.dataset.mode = 'recording';
            setControl('stop', 'Завершить запись');
            pause.hidden = false;
            renderState();
            void poll(session);
        },
        finish() {
            stopCapture();
            panel.dataset.mode = 'finishing';
            caption.textContent = 'Готовим запись';
        },
        review(levels = [], duration = 0) {
            // WebKit can defer reading the blob metadata until the first play.
            reviewDuration = duration;
            panel.dataset.mode = 'review';
            ribbon.setReview(levels);
            caption.textContent = 'Запись готова';
            syncPlayback();
        },
        reset(retry = false) {
            stopCapture();
            panel.dataset.mode = retry ? 'retry' : 'ready';
            syncPlayback();
            ribbon.setReview(null);
            reviewDuration = 0;
            showElapsed(0);
            const label = retry ? 'Получить запись повторно' : 'Начать запись';
            caption.textContent = retry ? label : 'Готово к записи';
            setControl(retry ? 'retry' : 'mic', label);
        },
        async togglePlayback() {
            if (playbackRequest) return;
            if (!audio.paused && !audio.ended) {
                audio.pause();
                return;
            }
            const request = audio.play();
            playbackRequest = request;
            try {
                await request;
            } catch (error) {
                if (playbackRequest === request && panel.dataset.mode === 'review') {
                    feedback.textContent = `Не удалось воспроизвести запись: ${error.message || error}`;
                }
            } finally {
                if (playbackRequest === request) playbackRequest = null;
            }
        },
        pausePlayback() {
            playbackRequest = null;
            audio.pause();
        },
    };
})();
