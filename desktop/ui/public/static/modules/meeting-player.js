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
    createVoiceRibbon(panel, matchMedia('(prefers-reduced-motion: reduce)'));

    function reset() {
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
            if (url === current && error.name !== 'AbortError') feedNote('Не удалось воспроизвести запись.', 'error');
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
        if (audio.error) reset();
    });
    for (const event of ['playing', 'pause', 'ended']) audio.addEventListener(event, sync);
    audio.addEventListener('timeupdate', () => {
        slider.value = audio.currentTime;
        elapsed.textContent = clock(audio.currentTime);
    });
    slider.oninput = () => { audio.currentTime = slider.valueAsNumber; };
    control.onclick = () => audio.paused ? play() : audio.pause();

    return {
        reset,
        get available() { return Boolean(url); },
        attach(file) {
            reset();
            url = URL.createObjectURL(file);
            audio.src = url;
            elapsed.textContent = '00:00';
            slider.value = 0;
        },
        seek(timestamp) {
            if (!url) return;
            audio.currentTime = timestamp.split(':').reduce((value, part) => value * 60 + Number(part), 0);
            void play();
        },
    };
})();
