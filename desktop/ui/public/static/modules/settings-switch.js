function initSettingsSwitch(input) {
    const track = input.nextElementSibling;
    const reducedMotion = window.matchMedia('(prefers-reduced-motion: reduce)');
    // Position and stretch coefficients from the DesignBookmark toggle.
    const position = { value: Number(input.checked), target: Number(input.checked), velocity: 0, stiffness: 320, damping: 18, precision: 0.001 };
    const stretch = { value: 0, target: 0, velocity: 0, stiffness: 300, damping: 20, precision: 0.001 };
    let frame = 0;
    let last = 0;
    const clamp = value => Math.max(0, Math.min(1, value));

    function render() {
        const progress = clamp(position.value);
        const growth = clamp(stretch.value) * 10;
        const offset = position.value * 20 - growth * (position.target ? progress : 0);
        track.style.setProperty('--switch-progress', `${progress * 100}%`);
        track.style.setProperty('--switch-growth', `${growth}px`);
        track.style.setProperty('--switch-offset', `${offset}px`);
    }

    function tick(now) {
        if (!input.isConnected || reducedMotion.matches) {
            setChecked(input.checked, false);
            return;
        }
        const dt = Math.max(0, Math.min((now - last) / 1000, 1 / 30));
        last = now;
        const positionSettled = advanceSpring(position, dt);
        const stretchSettled = advanceSpring(stretch, dt);
        render();
        frame = positionSettled && stretchSettled ? 0 : requestAnimationFrame(tick);
    }

    function setChecked(checked, animate = true) {
        input.checked = checked;
        const target = Number(checked);
        if (!animate || reducedMotion.matches) {
            cancelAnimationFrame(frame);
            frame = 0;
            position.value = position.target = target;
            position.velocity = stretch.value = stretch.velocity = 0;
            render();
            return;
        }
        if (target === position.target) return;
        position.target = target;
        stretch.velocity = 60;
        if (!frame) {
            last = performance.now();
            frame = requestAnimationFrame(tick);
        }
    }

    input.addEventListener('change', () => setChecked(input.checked));
    render();
    return setChecked;
}
