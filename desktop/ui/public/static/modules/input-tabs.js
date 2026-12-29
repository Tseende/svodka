// DesignBookmark Tab pill. Shared lead and trail spring presets, one per edge.
const inputTabList = document.getElementById('inputTabs');
const inputTabs = Array.from(inputTabList.querySelectorAll('[role="tab"]'));
const inputTabPanels = inputTabs.map(tab => document.getElementById(tab.getAttribute('aria-controls')));
const inputPill = inputTabList.querySelector('.segmented-pill');
const inputTabMotion = matchMedia('(prefers-reduced-motion: reduce)');
const tabPillLead = { stiffness: 620, damping: 36 };
const tabPillTrail = { stiffness: 190, damping: 19 };
const inputPillEdges = Array.from({ length: 2 }, () => ({
    value: 0, target: 0, velocity: 0, precision: 0.1,
}));
let inputPillFrame = null;
let inputPillLastFrame = 0;
let inputPillReady = false;

function renderInputPill() {
    const [left, right] = inputPillEdges;
    inputPill.style.transform = `translateX(${left.value.toFixed(2)}px)`;
    inputPill.style.width = `${Math.max(0, right.value - left.value).toFixed(2)}px`;
}

function animateInputPill(now) {
    const dt = Math.max(0, Math.min((now - inputPillLastFrame) / 1000, 1 / 30));
    inputPillLastFrame = now;
    const settled = inputPillEdges.map(edge => advanceSpring(edge, dt)).every(Boolean);
    renderInputPill();
    inputPillFrame = settled ? null : requestAnimationFrame(animateInputPill);
}

function moveInputPill(tab, direction = 0) {
    if (!tab.offsetWidth) return;
    const [left, right] = inputPillEdges;
    left.target = tab.offsetLeft;
    right.target = left.target + tab.offsetWidth;
    if (!direction || !inputPillReady || inputTabMotion.matches) {
        if (inputPillFrame !== null) cancelAnimationFrame(inputPillFrame);
        inputPillFrame = null;
        inputPillEdges.forEach(edge => {
            edge.value = edge.target;
            edge.velocity = 0;
        });
        inputPillReady = true;
        renderInputPill();
        return;
    }

    Object.assign(left, direction > 0 ? tabPillTrail : tabPillLead);
    Object.assign(right, direction > 0 ? tabPillLead : tabPillTrail);
    if (inputPillFrame === null) {
        inputPillLastFrame = performance.now();
        inputPillFrame = requestAnimationFrame(animateInputPill);
    }
}

function setInputMode(mode) {
    if (currentInputMode === 'record' && mode !== 'record'
        && (callRecordingActive || document.getElementById('callRecordBtn').disabled)) {
        showError('Сначала завершите запись звонка.');
        return false;
    }
    const index = inputTabs.findIndex(tab => tab.dataset.mode === mode);
    const previousIndex = inputTabs.findIndex(tab => tab.dataset.mode === currentInputMode);
    currentInputMode = mode;
    const headings = { record: 'Запись встречи', upload: 'Импорт файлов', text: 'Текст встречи' };
    document.getElementById('sourceHeading').textContent = headings[mode];
    callParticipants.hidden = mode !== 'record';
    if (mode !== 'record' && index !== previousIndex) callVoice.pausePlayback();
    inputTabs.forEach((tab, tabIndex) => {
        const selected = tabIndex === index;
        tab.setAttribute('aria-selected', String(selected));
        tab.tabIndex = selected ? 0 : -1;
        inputTabPanels[tabIndex].hidden = !selected;
    });
    if (index !== previousIndex || !inputPillReady) {
        moveInputPill(inputTabs[index], index - previousIndex);
    }
    updatePrimaryActionState();
    return true;
}

function initInputTabs() {
    const alignPill = () => moveInputPill(inputTabList.querySelector('[aria-selected="true"]'));
    const observer = new ResizeObserver(alignPill);
    inputTabs.forEach(tab => {
        observer.observe(tab);
        tab.addEventListener('click', () => setInputMode(tab.dataset.mode));
    });
    inputTabMotion.addEventListener('change', alignPill);
    inputTabList.addEventListener('keydown', event => {
        const index = inputTabs.indexOf(event.target);
        if (index === -1) return;
        const lastIndex = inputTabs.length - 1;
        let next;
        switch (event.key) {
            case 'ArrowLeft': next = index === 0 ? lastIndex : index - 1; break;
            case 'ArrowRight': next = index === lastIndex ? 0 : index + 1; break;
            case 'Home': next = 0; break;
            case 'End': next = lastIndex; break;
            default: return;
        }
        event.preventDefault();
        const tab = inputTabs[next];
        if (setInputMode(tab.dataset.mode)) tab.focus();
    });
}
