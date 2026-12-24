// The ribbon is decorative. Only the recorded waveform below it represents PCM samples.
function createVoiceRibbon(panel, reducedMotion) {
    const canvas = panel.querySelector('.voice-ribbon');
    const ctx = canvas.getContext('2d');
    if (!ctx) return () => {};
    const violet = ['#7144cd', '#9660ed', '#5266dd', '#069b9e', '#12a68b', '#6379e1', '#7447d2'];
    const aurora = ['#538aff', '#7bcaff', '#58f2dd', '#72ffc3', '#78d9ff', '#9786ff', '#df96ff'];
    const amplitude = { value: 0.8, target: 0.8, velocity: 0, stiffness: 150, damping: 15, precision: 0.001 };
    let frame = 0, last = 0, phase = 2.2, level = 0, visible = false;

    function paint() {
        const w = canvas.clientWidth, h = canvas.clientHeight;
        if (!w || !h) return;
        const ratio = Math.min(devicePixelRatio, 2);
        if (canvas.width !== Math.round(w * ratio) || canvas.height !== Math.round(h * ratio)) {
            canvas.width = Math.round(w * ratio);
            canvas.height = Math.round(h * ratio);
        }
        ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
        ctx.clearRect(0, 0, w, h);
        const mid = h * 0.51;
        const dark = document.documentElement.dataset.theme === 'dark';
        ctx.fillStyle = dark ? '#cec8ef33' : '#6658a738';
        for (let x = 0; x < w; x += 8) {
            const size = x % 40 === 0 ? 8 : 3;
            ctx.fillRect(x, mid - size / 2, 1, size);
        }
        const gradient = ctx.createLinearGradient(0, 0, w, 0);
        const colors = dark ? aurora : violet;
        colors.forEach((color, i) => gradient.addColorStop(i / (colors.length - 1), color));
        ctx.globalCompositeOperation = dark ? 'lighter' : 'source-over';
        ctx.strokeStyle = gradient;
        const t = phase;
        for (let j = 0; j < 39; j++) {
            const q = j / 38;
            ctx.beginPath();
            for (let x = 0; x <= w + 4; x += 4) {
                const u = Math.min(x / w, 1), k = u * 2 * Math.PI;
                const envelope = 0.17 + 0.83 * Math.sin(u * Math.PI) ** 1.4;
                const wave = Math.sin(k * 3.1 - t * 0.9 + q * 2.7) * (0.52 + 0.28 * Math.sin(k * 2 + t * 0.8))
                    + Math.sin(k * 5.2 + t * 0.42 - q * 1.6) * 0.31 + Math.sin(k * 1.7 + t * 0.7 + q) * 0.34;
                const lift = Math.tanh((wave + 0.42 * (q - 0.5) * Math.cos(k * 3.8 + t)) / 1.18);
                ctx.lineTo(x, mid + envelope * h * 0.178 * amplitude.value * lift);
            }
            ctx.lineWidth = j % 8 ? 0.75 : 1.4;
            ctx.globalAlpha = j % 8 ? 0.19 : 0.52;
            ctx.stroke();
        }
        ctx.globalAlpha = 1;
        ctx.globalCompositeOperation = 'source-over';
    }

    function tick(now) {
        frame = 0;
        if (!visible || document.hidden || panel.dataset.mode === 'review') return;
        const live = panel.dataset.mode === 'recording';
        const paused = panel.dataset.paused === 'true';
        const moving = !reducedMotion.matches && !paused && (live || panel.dataset.mode === 'ready');
        const delta = Math.min((now - last) / 1000, 0.05);
        if (delta >= (live ? 1 / 32 : 1 / 21) || !moving) {
            last = now;
            amplitude.target = paused ? 0.14 : live ? 0.35 + Math.sqrt(level) * 0.7 : 0.82;
            const settled = advanceSpring(amplitude, delta);
            if (moving) phase += delta * (live ? 1 : 0.48);
            if (reducedMotion.matches) amplitude.value = paused ? 0.14 : 0.8;
            paint();
            if (!moving && (settled || reducedMotion.matches)) return;
        }
        frame = requestAnimationFrame(tick);
    }
    function wake() {
        if (!frame && visible && !document.hidden) frame = requestAnimationFrame(tick);
    }
    new IntersectionObserver(([entry]) => { visible = entry.isIntersecting; wake(); }).observe(panel);
    new ResizeObserver(wake).observe(panel);
    new MutationObserver(wake).observe(panel, { attributes: true, attributeFilter: ['data-mode', 'data-paused'] });
    new MutationObserver(wake).observe(document.documentElement, { attributeFilter: ['data-theme'] });
    reducedMotion.addEventListener('change', wake);
    document.addEventListener('visibilitychange', wake);
    return value => { level = Math.min(1, Math.max(0, Number(value) || 0)); };
}
