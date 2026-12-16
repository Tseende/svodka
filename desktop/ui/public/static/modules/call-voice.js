// Waveform motion adapted from Kokonut UI's AI Voice (MIT).
const callVoice = (() => {
    const panel = document.getElementById('callCapturePanel');
    const caption = document.getElementById('callCaptureCaption');
    const timer = document.getElementById('callCaptureTimer');
    const waveform = panel.querySelector('.call-waveform-bars');
    const playedWaveform = panel.querySelector('.call-waveform-played');
    const ring = panel.querySelector('.call-voice-ring');
    const pause = document.getElementById('callPauseBtn');
    const control = document.getElementById('callRecordBtn');
    const audio = document.getElementById('audioPlayback');
    const feedback = document.getElementById('recordingStatus');
    const reducedMotion = matchMedia('(prefers-reduced-motion: reduce)');
    const setRibbonLevel = createVoiceRibbon(panel, reducedMotion);
    const sampleMs = 70;
    const barPitch = 5;
    const restLevel = 0.12;
    const bars = Array.from({ length: 49 }, () => document.createElement('span'));
    const playedBars = bars.slice(0, 48).map(() => document.createElement('span'));
    const samples = bars.map(() => restLevel);
    waveform.append(...bars);
    playedWaveform.append(...playedBars);
    let session = null;
    let changing = false;
    let frame = null;
    let pollTimer = null;
    let lastFrame = 0;
    let phase = 0;
    let ringLevel = 0;
    let playbackFrame = null;
    let playbackRequest = null;

    function renderBars(levels) {
        bars.forEach((bar, i) => { bar.style.transform = `scaleY(${(levels[i] ?? restLevel).toFixed(3)})`; });
    }

    function setControl(face, label) {
        control.dataset.face = face;
        control.setAttribute('aria-label', label);
        control.title = label;
    }

    function animate(now) {
        const dt = Math.min(now - lastFrame, 100);
        lastFrame = now;
        phase += dt / sampleMs;
        while (phase >= 1) {
            phase -= 1;
            samples.shift();
            samples.push(Math.max(restLevel, Math.min(1, session.level)));
            setRibbonLevel(session.level);
        }
        waveform.style.transform = `translateX(${-phase * barPitch}px)`;
        renderBars(samples);
        ringLevel += (samples.at(-1) - ringLevel) * 0.18;
        const lift = Math.max(0, ringLevel - restLevel);
        ring.style.transform = `scale(${1 + lift * 0.22})`;
        ring.style.opacity = 0.4 + lift * 0.8;
        frame = requestAnimationFrame(animate);
    }

    function updateWaveform() {
        if (frame !== null) cancelAnimationFrame(frame);
        frame = null;
        ring.style.opacity = '';
        ring.style.transform = '';
        if (!session) return;
        if (session.paused || reducedMotion.matches) {
            waveform.style.transform = '';
            renderBars(session.paused ? samples.fill(restLevel) : bars.map((_, i) =>
                0.25 + 0.5 * Math.abs(Math.sin(i * 0.55) * Math.cos(i * 0.21))));
            phase = 0;
            return;
        }
        lastFrame = performance.now();
        frame = requestAnimationFrame(animate);
    }

    function showElapsed(ms) {
        const seconds = Math.floor(ms / 1000);
        const text = [Math.floor(seconds / 3600), Math.floor(seconds / 60) % 60, seconds % 60]
            .map(value => String(value).padStart(2, '0')).join(':');
        if (timer.textContent !== text) timer.textContent = text;
    }

    function updatePlayhead() {
        const duration = Number.isFinite(audio.duration) && audio.duration > 0 ? audio.duration : 0;
        const progress = duration ? Math.min(1, audio.currentTime / duration) : 0;
        playedWaveform.style.clipPath = `inset(0 ${100 * (1 - progress)}% 0 0)`;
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
                }
            }
        } catch {
            if (session === current && current.revision === revision) current.level = 0;
        } finally {
            if (session === current) pollTimer = setTimeout(() => void poll(current), sampleMs);
        }
    }

    function renderState() {
        panel.dataset.paused = String(session.paused);
        caption.textContent = session.paused ? 'На паузе' : 'Идёт запись';
        pause.querySelector('span').textContent = session.paused ? 'Продолжить запись' : 'Пауза записи';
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
        waveform.style.transform = '';
        pause.hidden = true;
        delete panel.dataset.paused;
    }

    return {
        get changing() { return changing; },
        get reviewing() { return panel.dataset.mode === 'review'; },
        start(systemAudio) {
            session = { systemAudio, paused: false, level: 0, revision: 0 };
            setRibbonLevel(0);
            samples.fill(restLevel);
            phase = 0;
            ringLevel = 0;
            showElapsed(0);
            panel.dataset.mode = 'recording';
            setControl('stop', 'Остановить запись');
            pause.hidden = false;
            renderState();
            void poll(session);
        },
        finish() {
            stopCapture();
            panel.dataset.mode = 'finishing';
            caption.textContent = 'Готовим запись';
        },
        review(levels = []) {
            panel.dataset.mode = 'review';
            const review = playedBars.map((_, i) => Math.max(restLevel, levels[i] ?? 0));
            renderBars(review);
            playedBars.forEach((bar, i) => { bar.style.transform = `scaleY(${review[i].toFixed(3)})`; });
            caption.textContent = 'Запись звонка готова';
            syncPlayback();
        },
        reset(retry = false) {
            stopCapture();
            panel.dataset.mode = retry ? 'retry' : 'ready';
            syncPlayback();
            renderBars(samples.fill(restLevel));
            showElapsed(0);
            const label = retry ? 'Получить запись повторно' : 'Начать запись звонка';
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
