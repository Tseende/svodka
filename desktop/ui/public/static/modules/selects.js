// ===== selects — функции 873–1008, 1422 (строки исходника) =====
function closeAllCustomSelects() {
    document.querySelectorAll('.custom-select').forEach(wrapper => {
        wrapper.classList.remove('is-open');
        wrapper.classList.remove('open-up');
        const trigger = wrapper.querySelector('.custom-select-trigger');
        if (trigger) {
            trigger.setAttribute('aria-expanded', 'false');
        }
    });
}

function syncCustomSelect(wrapper) {
    const selectId = wrapper?.dataset?.selectTarget;
    const select = selectId ? document.getElementById(selectId) : null;
    const triggerLabel = wrapper?.querySelector('.custom-select-label');
    const options = wrapper ? Array.from(wrapper.querySelectorAll('.custom-select-option')) : [];

    if (!select || !triggerLabel) {
        return;
    }

    const selectedOption = select.options[select.selectedIndex];
    triggerLabel.textContent = selectedOption ? selectedOption.textContent.trim() : '';
    const icon = wrapper.querySelector('.model-select-icon');
    if (icon) {
        icon.replaceChildren(...(selectedOption ? [modelIcon(selectedOption.value)] : []));
        icon.parentElement.disabled = !selectedOption;
        triggerLabel.title = triggerLabel.textContent;
    }

    options.forEach(option => {
        const isSelected = option.dataset.value === select.value;
        option.classList.toggle('is-selected', isSelected);
        option.tabIndex = -1;
        option.setAttribute('role', 'option');
        option.setAttribute('aria-selected', isSelected ? 'true' : 'false');
    });
}

function positionCustomSelectMenu(wrapper) {
    if (!wrapper) {
        return;
    }

    const menu = wrapper.querySelector('.custom-select-menu');
    if (!menu) {
        return;
    }

    wrapper.classList.remove('open-up');

    const rect = wrapper.getBoundingClientRect();
    const menuHeight = menu.scrollHeight || 0;
    const viewportHeight = window.innerHeight || document.documentElement.clientHeight;
    const spaceBelow = viewportHeight - rect.bottom;
    const spaceAbove = rect.top;
    const requiredHeight = menuHeight + 16;

    if (spaceBelow < requiredHeight && spaceAbove > spaceBelow) {
        wrapper.classList.add('open-up');
    }
}

function initCustomSelects() {
    document.querySelectorAll('.custom-select').forEach(wrapper => {
        const selectId = wrapper.dataset.selectTarget;
        const select = document.getElementById(selectId);
        const trigger = wrapper.querySelector('.custom-select-trigger');
        const menu = wrapper.querySelector('.custom-select-menu');

        if (!select || !trigger || !menu) {
            return;
        }

        const refresh = () => syncCustomSelect(wrapper);
        const visibleOptions = () => Array.from(menu.querySelectorAll('.custom-select-option:not([hidden])'));

        function openMenu() {
            closeAllCustomSelects();
            wrapper.classList.add('is-open');
            trigger.setAttribute('aria-expanded', 'true');
            positionCustomSelectMenu(wrapper);
            const options = visibleOptions();
            const option = options.find(item => item.dataset.value === select.value) || options[0];
            option?.focus({ preventScroll: true });
            if (option) menu.scrollTop = Math.max(0, option.offsetTop - menu.clientHeight + option.offsetHeight);
        }

        trigger.addEventListener('click', (event) => {
            event.preventDefault();
            event.stopPropagation();
            if (wrapper.classList.contains('is-open')) closeAllCustomSelects();
            else openMenu();
        });

        menu.addEventListener('click', (event) => {
            const option = event.target.closest('.custom-select-option');
            if (!option || option.hidden) return;
            event.preventDefault();
            event.stopPropagation();

            select.value = option.dataset.value;
            select.dispatchEvent(new Event('change', { bubbles: true }));
            trigger.focus({ preventScroll: true });
            closeAllCustomSelects();
        });

        wrapper.addEventListener('keydown', (event) => {
            const { key } = event;
            const open = wrapper.classList.contains('is-open');
            if (!open && (key === 'ArrowDown' || key === 'ArrowUp')) {
                event.preventDefault();
                openMenu();
            } else if (open && key === 'Escape') {
                event.preventDefault();
                trigger.focus({ preventScroll: true });
                closeAllCustomSelects();
            } else if (open && ['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(key)) {
                event.preventDefault();
                const options = visibleOptions();
                const index = options.indexOf(document.activeElement);
                const step = key === 'ArrowDown' ? 1 : -1;
                const next = key === 'Home' ? 0 : key === 'End' ? options.length - 1 : index + step;
                options[Math.max(0, Math.min(next, options.length - 1))]?.focus();
            }
        });

        wrapper.addEventListener('focusout', (event) => {
            if (wrapper.classList.contains('is-open') && event.relatedTarget && !wrapper.contains(event.relatedTarget)) {
                closeAllCustomSelects();
            }
        });

        select.addEventListener('change', refresh);
        refresh();
    });

    document.addEventListener('click', closeAllCustomSelects);

    window.addEventListener('resize', () => {
        const openWrapper = document.querySelector('.custom-select.is-open');
        if (openWrapper) {
            positionCustomSelectMenu(openWrapper);
        }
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
    const wrapper = document.querySelector('[data-select-target="analysisType"]');
    let inputs = [];
    let savedHidden = new Set();

    function applyVisibility(hidden) {
        const options = Array.from(select.options);
        const visible = options.filter(option => !hidden.has(option.value));
        if (!visible.length && options.length) visible.push(...options);
        const shown = new Set(visible.map(option => option.value));
        options.forEach(option => {
            option.hidden = !shown.has(option.value);
            option.disabled = option.hidden;
        });
        if (visible.length && !shown.has(select.value)) select.value = visible[0].value;
        if (wrapper) {
            wrapper.querySelectorAll('.custom-select-option').forEach(button => {
                button.hidden = !shown.has(button.dataset.value);
            });
            syncCustomSelect(wrapper);
        }
        inputs.forEach(input => {
            input.checked = shown.has(input.value);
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
                label.className = 'switch-row';
                const input = document.createElement('input');
                input.type = 'checkbox';
                input.value = option.value;
                const name = document.createElement('span');
                name.textContent = option.text;
                label.append(input, name);
                inputs.push(input);
                return label;
            });
            container.replaceChildren(...labels);
        }
        let hidden = [];
        try {
            const saved = JSON.parse(localStorage.getItem(REPORT_TYPES_STORAGE_KEY));
            if (Array.isArray(saved)) hidden = saved;
        } catch (_) {}
        savedHidden = new Set(hidden);
        applyVisibility(savedHidden);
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
