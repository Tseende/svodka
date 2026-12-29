// A result owns only its current session's Blob URL. Never replay a previous
// meeting just because a history item has the same filename.
const meetingPlayer = (() => {
    const panel = document.querySelector('.meeting-player');
    const audio = panel.querySelector('audio');
    const control = panel.querySelector('button');
    const slider = panel.querySelector('input');
    const elapsed = panel.querySelector('.player-position');
    const duration = panel.querySelector('.player-duration');
    let url = null;
    let currentFile = null;
    let saved = null;
    let convert = null;
    let generation = 0;
    let clip = null;
    let timer;
    function stopClip() {
        if (timer) clearInterval(timer);
        timer = null;
        if (clip) {
            clip.button.classList.remove('is-playing');
            clip.button.title = 'Прослушать реплику';
        }
        clip = null;
    }
    function checkEnd() {
        if (!clip || audio.currentTime < clip.end) return;
        audio.pause();
        stopClip();
    }
    function attach(file) {
        reset();
        currentFile = file;
        url = URL.createObjectURL(file);
        audio.src = url;
        elapsed.textContent = '00:00';
        slider.value = 0;
    }
    async function ensureAudio() {
        if (url) return true;
        if (!saved && !convert) return false;
        const ticket = ++generation;
        try {
            let response;
            if (saved) {
                response = await fetch('/api/history/' + saved + '/audio',{cache:'no-store'});
            } else {
                const form = new FormData();
                form.append('file',convert);
                response = await fetch('/api/preview',{method:'POST',body:form});
            }
            if (!response.ok) throw new Error();
            const file = await response.blob();
            if (ticket !== generation) return false;
            attach(file);
            return true;
        } catch {
            if (ticket === generation) feedNote('Не удалось открыть аудио встречи.', 'error');
            return false;
        }
    }
    createVoiceRibbon(panel, matchMedia('(prefers-reduced-motion: reduce)'));

    function reset() {
        generation++;
        saved = currentFile = convert = null;
        stopClip();
        panel.hidden = true;
        if (!url) return;
        audio.pause();
        audio.removeAttribute('src');
        audio.load();
        URL.revokeObjectURL(url);
        url = null;
    }

    function sync() {
        const playing = !audio.paused && !audio.ended;
        panel.dataset.mode = playing ? 'ready' : 'idle';
        control.querySelector('use').setAttribute('href', playing ? '#i-player-pause' : '#i-player-play');
        control.title = playing ? 'Пауза' : 'Прослушать запись';
        control.setAttribute('aria-label', control.title);
    }

    function clock(seconds) {
        return [Math.floor(seconds / 60), Math.floor(seconds % 60)]
            .map(part => String(part).padStart(2, '0')).join(':');
    }

    async function play() {
        const current = url;
        try {
            await audio.play();
        } catch (error) {
            if (url === current && error.name !== 'AbortError') {
                stopClip();
                feedNote('Не удалось воспроизвести запись.', 'error');
            }
        }
    }

    audio.addEventListener('loadedmetadata', () => {
        if (!url || !Number.isFinite(audio.duration) || audio.duration <= 0) return;
        slider.max = audio.duration;
        duration.textContent = clock(audio.duration);
        panel.hidden = false;
        sync();
    });
    audio.addEventListener('error', () => {
        if (audio.error && url) {
            const original = currentFile;
            reset();
            if (original?.name) {
                convert = currentFile = original;
            } else {
                feedNote('Не удалось воспроизвести этот формат аудио.', 'error');
            }
        }
    });
    audio.addEventListener('ended',stopClip);
    for (const event of ['playing', 'pause', 'ended']) audio.addEventListener(event, sync);
    audio.addEventListener('timeupdate', () => {
        checkEnd();
        slider.value = audio.currentTime;
        elapsed.textContent = clock(audio.currentTime);
    });
    slider.oninput = () => { stopClip(); audio.currentTime = slider.valueAsNumber; };
    control.onclick = () => {
        if (audio.paused) return play();
        audio.pause();
        stopClip();
    };

    return {
        reset,
        get available() { return Boolean(url || saved || convert); },
        get file() { return currentFile; },
        attach,
        restore(id, file, retained) {
            if (file) attach(file);
            else if (retained) saved = id;
        },
        async fragment(segment, button) {
            if (!url && !await ensureAudio()) return;
            if (!button.isConnected) return;
            if (clip?.button === button && !audio.paused) {
                audio.pause();
                stopClip();
                return;
            }
            stopClip();
            clip = {button,end:segment.end_ms / 1000};
            button.title = 'Пауза';
            button.classList.add('is-playing');
            audio.currentTime = segment.start_ms / 1000;
            timer = setInterval(checkEnd,35);
            await play();
        },
        async seek(timestamp) {
            if (!url && !await ensureAudio()) return;
            stopClip();
            audio.currentTime = timestamp.split(':').reduce((value, part) => value * 60 + Number(part), 0);
            void play();
        },
    };
})();
