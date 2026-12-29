const NAV_COLLAPSED_STORAGE_KEY = 'openspeek.navCollapsed';

// Sidebar Collapse from DesignBookmark uses 260/24 for width, 300/26 for
// labels and 300/22 for the toggle. Keep the same spring settings in our layout.
function initNavigation() {
    const rail = document.getElementById('navRail');
    const toggle = document.getElementById('navCollapse');
    const header = document.getElementById('historyCommandMount');
    const recent = document.getElementById('recentTranscripts');
    const desktop = matchMedia('(min-width: 701px)');
    const desktopNarrow = matchMedia('(max-width: 900px)');
    const reducedMotion = matchMedia('(prefers-reduced-motion: reduce)');
    const controls = [...rail.querySelectorAll('.sidebar-top button, .sidebar-footer-actions button')]
        .map(button => ({ button, icon: button.querySelector('svg') }));
    const labels = [
        ...rail.querySelectorAll('.sidebar-top .sidebar-label'),
        recent,
        document.querySelector('#openSettings .sidebar-label'),
    ].map(element => ({
        element, value: 1, velocity: 0, target: 1, stiffness: 300, damping: 26, precision: 0.002, delay: 0,
    }));
    const width = { value: 0, velocity: 0, target: 0, stiffness: 260, damping: 24, precision: 0.15 };
    const position = { value: 0, velocity: 0, target: 1, stiffness: 300, damping: 22, precision: 0.002 };
    let desktopCollapsed = localStorage.getItem(NAV_COLLAPSED_STORAGE_KEY) === '1';
    let collapsed = desktop.matches ? desktopCollapsed : true;
    let frame = 0;

    function updateToggle() {
        rail.classList.toggle('is-collapsed', collapsed);
        if (collapsed && header.contains(document.activeElement)) toggle.focus({ preventScroll: true });
        header.hidden = collapsed;
        const title = desktop.matches
            ? (collapsed ? 'Развернуть боковую панель' : 'Свернуть боковую панель')
            : (collapsed ? 'Показать историю встреч' : 'Скрыть историю встреч');
        toggle.title = title;
        toggle.setAttribute('aria-label', title);
        toggle.setAttribute('aria-expanded', String(!collapsed));
    }

    function clearControlOffsets() {
        for (const { button } of controls) button.style.removeProperty('transform');
    }

    function settle() {
        cancelAnimationFrame(frame);
        frame = 0;
        rail.classList.remove('is-animating');
        rail.style.removeProperty('--rail-animated-width');
        clearControlOffsets();
        if (collapsed && recent.contains(document.activeElement)) toggle.focus({ preventScroll: true });
        recent.hidden = collapsed;
        recent.inert = collapsed;
        for (const label of labels) {
            label.element.style.removeProperty('opacity');
            label.element.style.removeProperty('transform');
            label.value = collapsed ? 0 : 1;
            label.velocity = 0;
        }
        width.velocity = 0;
    }

    function animate() {
        cancelAnimationFrame(frame);
        const previousWidth = rail.getBoundingClientRect().width;
        const previousIcons = controls.map(({ icon }) => icon.getBoundingClientRect());
        rail.classList.add('is-animating');
        rail.style.removeProperty('--rail-animated-width');
        clearControlOffsets();
        recent.hidden = false;
        if (collapsed && recent.contains(document.activeElement)) toggle.focus({ preventScroll: true });
        recent.inert = collapsed;
        updateToggle();

        width.value = previousWidth;
        width.target = rail.getBoundingClientRect().width;
        position.value = 0;
        position.velocity = 0;
        const offsets = controls.map(({ icon }, index) => {
            const end = icon.getBoundingClientRect();
            const start = previousIcons[index];
            return { x: start.left - end.left, y: start.top - end.top };
        });
        labels.forEach((label, index) => {
            label.target = collapsed ? 0 : 1;
            label.delay = !collapsed && label.value < 0.02 ? 0.06 + index * 0.04 : 0;
        });

        function paint() {
            rail.style.setProperty('--rail-animated-width', `${width.value}px`);
            controls.forEach(({ button }, index) => {
                const remaining = 1 - position.value;
                const { x, y } = offsets[index];
                button.style.transform = `translate(${x * remaining}px, ${y * remaining}px)`;
            });
            for (const { element, value } of labels) {
                const opacity = Math.max(0, Math.min(1, value));
                element.style.opacity = opacity;
                if (element !== recent) element.style.transform = `translateX(${-10 * (1 - opacity)}px)`;
            }
        }

        let last = performance.now();
        function draw(now) {
            const dt = Math.max(0, Math.min((now - last) / 1000, 1 / 30));
            last = now;
            const widthSettled = advanceSpring(width, dt);
            const positionSettled = advanceSpring(position, dt);
            const labelsSettled = labels.map(label => {
                const delay = label.delay;
                label.delay = Math.max(0, delay - dt);
                return !label.delay && advanceSpring(label, Math.max(0, dt - delay));
            }).every(Boolean);
            if (widthSettled && positionSettled && labelsSettled) {
                settle();
            } else {
                paint();
                frame = requestAnimationFrame(draw);
            }
        }

        paint();
        frame = requestAnimationFrame(draw);
    }

    updateToggle();
    settle();
    toggle.addEventListener('click', () => {
        collapsed = !collapsed;
        if (desktop.matches) {
            desktopCollapsed = collapsed;
            localStorage.setItem(NAV_COLLAPSED_STORAGE_KEY, collapsed ? '1' : '0');
        }
        if (desktop.matches && !reducedMotion.matches) {
            animate();
        } else {
            updateToggle();
            settle();
        }
    });
    desktop.addEventListener('change', () => {
        collapsed = desktop.matches ? desktopCollapsed : true;
        updateToggle();
        settle();
    });
    for (const query of [desktopNarrow, reducedMotion]) {
        query.addEventListener('change', settle);
    }
}

async function openSettingsWindow() {
    try {
        const preference = getPreferredTheme();
        await window.__openSpeekInvoke('open_settings_window', {
            dark: resolveTheme(preference) === 'dark',
            followSystem: preference === 'system',
        });
    } catch (error) {
        showError(`Не удалось открыть настройки. ${error.message || error}`);
    }
}
