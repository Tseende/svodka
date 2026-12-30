const selectOpeningAnimations = new WeakMap();

function animateCustomSelectOpening(menu, openUp) {
    if (window.matchMedia('(prefers-reduced-motion: reduce)').matches) return;

    // Dynamic Menu uses separate springs for the width, height and options.
    const springs = [[320, 26], [240, 22], [260, 22]].map(([stiffness, damping]) => ({
        stiffness, damping, value: 0, target: 1, velocity: 0, precision: 0.001,
    }));
    const panelFrames = [];
    const optionFrames = [];
    const clamp = value => Math.max(0, Math.min(1, value));
    const direction = openUp ? -1 : 1;
    const frameInterval = 1000 / 60;

    function addFrame() {
        const [width, height, option] = springs.map(spring => spring.value);
        const scaleX = 0.5 + clamp(width) * 0.5;
        const scaleY = clamp(height);
        // Transform the panel and its shadow together so the shadow stays visible during opening.
        panelFrames.push({
            opacity: scaleY,
            transform: `translateY(${direction * (height - 1) * 4}px) scale(${scaleX}, ${scaleY})`,
        });
        optionFrames.push({
            opacity: clamp(option),
            transform: `translateY(${direction * (1 - option) * 18}px)`,
        });
    }

    addFrame();
    for (let frame = 0; frame < 60; frame += 1) {
        const settled = springs.map(spring => advanceSpring(spring, frameInterval / 1000));
        addFrame();
        if (settled.every(Boolean)) break;
    }

    const duration = (panelFrames.length - 1) * frameInterval;
    const animations = [menu.animate(panelFrames, { duration })];
    [...menu.querySelectorAll('.custom-select-option:not([hidden])')].forEach((option, index) => {
        animations.push(option.animate(optionFrames, {
            duration, delay: 80 + Math.min(index, 4) * 50, fill: 'backwards',
        }));
    });
    selectOpeningAnimations.set(menu, animations);
}

function closeCustomSelect(wrapper) {
    const menu = wrapper.querySelector('.custom-select-menu');
    selectOpeningAnimations.get(menu)?.forEach(animation => animation.cancel());
    selectOpeningAnimations.delete(menu);
    wrapper.classList.remove('is-open', 'open-up');
    wrapper.querySelector('.custom-select-trigger').setAttribute('aria-expanded', 'false');
}

function closeAllCustomSelects() {
    document.querySelectorAll('.custom-select.is-open').forEach(closeCustomSelect);
}

function syncCustomSelect(select) {
    const wrapper = select.closest('.custom-select');
    if (!wrapper) return;

    const trigger = wrapper.querySelector('.custom-select-trigger');
    const triggerLabel = trigger.querySelector('.custom-select-label');
    const selected = select.selectedOptions[0];
    const label = selected?.text.trim() || '';
    triggerLabel.textContent = label;
    triggerLabel.title = label;
    trigger.disabled = select.disabled || !wrapper.querySelector('.custom-select-option:not([hidden]):not([disabled])');
    const icon = wrapper.querySelector('.model-select-icon');
    if (icon) icon.replaceChildren(...(selected && (selected.value || select.id === 'textProvider') ? [modelIcon(selected.value, select.id)] : []));

    for (const option of wrapper.querySelectorAll('.custom-select-option')) {
        const isSelected = option.dataset.value === selected?.value;
        option.classList.toggle('is-selected', isSelected);
        option.setAttribute('aria-selected', String(isSelected));
    }
}

function renderCustomSelectOptions(select) {
    const wrapper = select.closest('.custom-select');
    if (!wrapper) return;

    const menu = wrapper.querySelector('.custom-select-menu');
    const restoreFocus = menu.contains(document.activeElement);
    const withIcons = select.hasAttribute('data-model-select');
    closeCustomSelect(wrapper);
    menu.replaceChildren(...Array.from(select.options, option => {
        const button = document.createElement('button');
        button.type = 'button';
        button.className = 'custom-select-option';
        button.dataset.value = option.value;
        button.hidden = option.hidden;
        button.disabled = option.disabled;
        button.tabIndex = -1;
        button.setAttribute('role', 'option');
        if (withIcons) button.append(modelIcon(option.value, select.id));
        if (option.dataset.description) {
            const copy = document.createElement('span');
            const description = document.createElement('small');
            description.className = 'custom-select-option-description';
            description.textContent = option.dataset.description;
            copy.append(option.text, description);
            button.append(copy);
        } else {
            button.append(option.text);
        }
        return button;
    }));
    syncCustomSelect(select);
    if (restoreFocus) wrapper.querySelector('.custom-select-trigger').focus({ preventScroll: true });
}

function positionCustomSelectMenu(wrapper, menu) {
    const bounds = wrapper.getBoundingClientRect();
    const scrollArea = wrapper.closest('.settings-content,.app-main-content')?.getBoundingClientRect();
    // A long template list must leave pause and stop reachable while recording.
    const capture = wrapper.closest('#quickSettings')
        ? document.querySelector('#callCapturePanel[data-mode="recording"] #callRecordBtn')
        : null;
    const spaceBelow = Math.min(window.innerHeight, scrollArea?.bottom ?? Infinity,
        capture?.getBoundingClientRect().top ?? Infinity) - bounds.bottom;
    const spaceAbove = bounds.top - Math.max(0, scrollArea?.top ?? 0);
    const openUp = spaceBelow < Math.min(menu.scrollHeight, 300) + 8 && spaceAbove > spaceBelow;
    wrapper.classList.toggle('open-up', openUp);
    menu.style.setProperty('--select-menu-height', `${Math.max(0, Math.min(300, (openUp ? spaceAbove : spaceBelow) - 8))}px`);
}

function initCustomSelects() {
    for (const select of document.querySelectorAll('select')) {
        const label = select.labels[0];
        if (!select.id || !label) continue;

        const withIcons = select.hasAttribute('data-model-select');
        const wrapper = document.createElement('div');
        wrapper.className = withIcons ? 'custom-select model-select' : 'custom-select';
        wrapper.innerHTML = `
            <button type="button" class="custom-select-trigger" aria-haspopup="listbox" aria-expanded="false">
                ${withIcons ? '<span class="model-select-icon" aria-hidden="true"></span>' : ''}
                <span class="custom-select-label"></span>
            </button>
            <div class="custom-select-menu" role="listbox"></div>
        `;
        select.before(wrapper);
        wrapper.appendChild(select);
        select.hidden = true;

        const trigger = wrapper.querySelector('.custom-select-trigger');
        const valueLabel = trigger.querySelector('.custom-select-label');
        const menu = wrapper.querySelector('.custom-select-menu');
        trigger.id = `${select.id}Button`;
        valueLabel.id = `${select.id}Value`;
        menu.id = `${select.id}Options`;
        label.id ||= `${select.id}Label`;
        label.htmlFor = trigger.id;
        trigger.setAttribute('aria-labelledby', `${label.id} ${valueLabel.id}`);
        trigger.setAttribute('aria-controls', menu.id);
        menu.setAttribute('aria-labelledby', label.id);
        const description = select.getAttribute('aria-describedby');
        if (description) trigger.setAttribute('aria-describedby', description);

        const enabledOptions = () => [...menu.querySelectorAll('.custom-select-option:not([hidden]):not(:disabled)')];
        let search = '';
        let lastSearch = 0;

        function openMenu() {
            if (trigger.matches(':disabled')) return;
            closeAllCustomSelects();
            search = '';
            wrapper.classList.add('is-open');
            trigger.setAttribute('aria-expanded', 'true');
            positionCustomSelectMenu(wrapper, menu);
            const options = enabledOptions();
            const option = options.find(item => item.dataset.value === select.value) || options[0];
            option?.focus({ preventScroll: true });
            if (option) menu.scrollTop = Math.max(0, option.offsetTop - menu.clientHeight + option.offsetHeight);
            animateCustomSelectOpening(menu, wrapper.classList.contains('open-up'));
        }

        trigger.addEventListener('click', event => {
            event.stopPropagation();
            if (wrapper.classList.contains('is-open')) closeCustomSelect(wrapper);
            else openMenu();
        });

        menu.addEventListener('click', event => {
            const option = event.target.closest('.custom-select-option');
            if (!option || option.hidden || option.disabled || trigger.matches(':disabled')) return;
            event.stopPropagation();
            closeCustomSelect(wrapper);
            if (select.value !== option.dataset.value) {
                select.value = option.dataset.value;
                select.dispatchEvent(new Event('input', { bubbles: true }));
                select.dispatchEvent(new Event('change', { bubbles: true }));
                syncCustomSelect(select);
            }
            trigger.focus({ preventScroll: true });
        });

        wrapper.addEventListener('keydown', event => {
            const { key } = event;
            const open = wrapper.classList.contains('is-open');
            if (!open && (key === 'ArrowDown' || key === 'ArrowUp')) {
                event.preventDefault();
                openMenu();
                return;
            }
            if (!open) return;
            if (key === 'Escape') {
                event.preventDefault();
                event.stopPropagation();
                closeCustomSelect(wrapper);
                trigger.focus({ preventScroll: true });
                return;
            }

            const options = enabledOptions();
            const index = options.indexOf(document.activeElement);
            if (['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(key)) {
                event.preventDefault();
                const step = key === 'ArrowDown' ? 1 : -1;
                const next = key === 'Home' ? 0 : key === 'End' ? options.length - 1 : index + step;
                options[Math.max(0, Math.min(next, options.length - 1))]?.focus();
            } else if (key.length === 1 && key !== ' ' && !event.ctrlKey && !event.metaKey && !event.altKey) {
                event.preventDefault();
                const now = performance.now();
                const letter = key.toLocaleLowerCase();
                search = now - lastSearch > 650 || search === letter ? letter : search + letter;
                lastSearch = now;
                const start = index + (search.length === 1 ? 1 : 0);
                const ordered = [...options.slice(Math.max(start, 0)), ...options.slice(0, Math.max(start, 0))];
                ordered.find(option => option.textContent.trim().toLocaleLowerCase().startsWith(search))?.focus();
            }
        });

        wrapper.addEventListener('focusout', event => {
            if (event.relatedTarget && !wrapper.contains(event.relatedTarget)) closeCustomSelect(wrapper);
        });
        renderCustomSelectOptions(select);
    }

    document.addEventListener('click', closeAllCustomSelects);
    window.addEventListener('resize', () => {
        const wrapper = document.querySelector('.custom-select.is-open');
        if (wrapper) positionCustomSelectMenu(wrapper, wrapper.querySelector('.custom-select-menu'));
    });
}

function getSelectLabel(select, value) {
    if (!select) {
        return '';
    }

    const option = Array.from(select.options).find(item => item.value === value);
    return option ? option.textContent.trim() : '';
}

function initReportTypeVisibility(select) {
    const container = document.getElementById('reportTypeOptions');
    const showAll = document.getElementById('showAllReportTypes');
    let inputs = [];
    const switchSetters = new WeakMap();
    let savedHidden = new Set();

    function applyVisibility(hidden, animate = true) {
        const options = Array.from(select.options);
        const visible = options.filter(option => !hidden.has(option.value));
        if (!visible.length && options.length) visible.push(...options);
        const shown = new Set(visible.map(option => option.value));
        options.forEach(option => {
            option.hidden = !shown.has(option.value);
            option.disabled = option.hidden;
        });
        if (visible.length && !shown.has(select.value)) select.value = visible[0].value;
        renderCustomSelectOptions(select);
        inputs.forEach(input => {
            switchSetters.get(input)(shown.has(input.value), animate);
            input.disabled = input.checked && shown.size === 1;
        });
        if (showAll) showAll.disabled = options.every(option => shown.has(option.value));
    }

    function saveVisibility(hidden) {
        savedHidden = hidden;
        localStorage.setItem(REPORT_TYPES_STORAGE_KEY, JSON.stringify([...hidden]));
        applyVisibility(hidden);
    }

    function refreshControls() {
        if (container) {
            inputs = [];
            const labels = Array.from(select.options, option => {
                const label = document.createElement('label');
                label.className = 'report-type-option';
                const input = document.createElement('input');
                input.type = 'checkbox';
                input.value = option.value;
                input.setAttribute('role', 'switch');
                const name = document.createElement('span');
                name.textContent = option.text;
                const control = document.createElement('span');
                control.className = 'settings-switch';
                const track = document.createElement('span');
                track.className = 'settings-switch-track';
                track.setAttribute('aria-hidden', 'true');
                control.append(input, track);
                switchSetters.set(input, initSettingsSwitch(input));
                const row = document.createElement('div');
                row.className = 'report-type-option';
                label.className = 'report-type-toggle';
                input.setAttribute('aria-label', 'Показывать в меню: ' + option.text);
                label.append(control);
                const actions = document.createElement('div');
                actions.className = 'report-template-row-actions';
                for (const [action, icon, verb] of [
                    ['edit', 'i-pencil', 'Изменить'],
                    ['delete', 'i-trash', 'Удалить'],
                ]) {
                    const button = document.createElement('button');
                    button.type = 'button';
                    button.className = 'icon-button icon-button-small';
                    button.dataset.templateAction = action;
                    button.dataset.templateId = option.dataset.reportTemplate;
                    button.title = `${verb} шаблон «${option.text}»`;
                    button.setAttribute('aria-label', button.title);
                    button.append(appIcon(icon));
                    actions.append(button);
                }
                row.append(name, actions, label);
                inputs.push(input);
                return row;
            });
            container.replaceChildren();
            let previousGroup;
            for (const [index, row] of labels.entries()) {
                const group = Number(select.options[index].dataset.reportTemplate) < 0
                    ? 'Встроенные' : 'Мои шаблоны';
                if (group !== previousGroup) {
                    const heading = document.createElement('h3');
                    heading.textContent = group;
                    container.append(heading);
                    previousGroup = group;
                }
                container.append(row);
            }
        }
        let hidden = [];
        try {
            const saved = JSON.parse(localStorage.getItem(REPORT_TYPES_STORAGE_KEY));
            if (Array.isArray(saved)) hidden = saved;
        } catch (_) {}
        savedHidden = new Set(hidden);
        applyVisibility(savedHidden, false);
    }

    container?.addEventListener('change', () => {
        const hidden = new Set(savedHidden);
        for (const input of inputs) {
            if (input.checked) hidden.delete(input.value);
            else hidden.add(input.value);
        }
        saveVisibility(hidden);
    });
    showAll?.addEventListener('click', () => saveVisibility(new Set()));
    window.addEventListener('storage', event => {
        if (event.key === REPORT_TYPES_STORAGE_KEY || event.key === null) refreshControls();
    });
    refreshControls();
    return refreshControls;
}
