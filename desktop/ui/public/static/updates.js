(function initUpdates() {
    const button = document.getElementById('updateToggle');
    const icon = button.querySelector('use');
    const message = document.getElementById('updateMessage');
    const pendingKey = 'openspeek.update.installing';
    let latest = null;
    let installedVersion = '';
    let phase = '';
    let notice = '';
    let receivedEvent = false;

    function render() {
        const { state, version, percent } = latest || {};
        const mode = phase || (installedVersion && ['idle', 'checking', 'disabled', 'error'].includes(state)
            ? 'installed' : state);
        const busy = mode === 'downloading' || mode === 'installing';
        const actionable = mode === 'available' || mode === 'ready';
        const descriptions = {
            available: `Скачать и установить svodka ${version}`,
            ready: `Установить svodka ${version}`,
            downloading: 'Скачивается обновление svodka',
            installing: 'Устанавливается обновление svodka',
            installed: `svodka обновлён до ${installedVersion}`,
        };
        const description = descriptions[mode] || '';
        const progress = mode === 'downloading' && percent != null ? ` · ${percent}%` : '';
        button.hidden = !description;
        button.disabled = !actionable;
        button.dataset.state = mode || 'idle';
        button.classList.toggle('is-busy', busy);
        button.setAttribute('aria-label', description + progress);
        icon.setAttribute('href', mode === 'installed' ? '#i-check' : '#i-download');
        message.classList.toggle('visually-hidden', !notice);
        const text = notice || description;
        if (message.textContent !== text) message.textContent = text;
    }

    function workInProgress() {
        return transcriptInProgress() || chatSending || dictationRecording
            || document.getElementById('nativeDictationBtn').disabled;
    }

    function showBusyNotice() {
        notice = 'Дождитесь завершения текущей задачи.';
        render();
    }

    document.addEventListener('native-update-state', event => {
        receivedEvent = true;
        latest = event.detail;
        render();
    });

    button.addEventListener('click', async () => {
        if (phase || !['available', 'ready'].includes(latest?.state)) return;
        if (workInProgress()) {
            showBusyNotice();
            return;
        }
        const { state, version } = latest;
        notice = '';
        phase = state === 'available' ? 'downloading' : 'installing';
        render();
        try {
            if (state === 'available') await window.__openSpeekInvoke('prepare_update', { version });
            if (workInProgress()) {
                phase = '';
                showBusyNotice();
                return;
            }
            phase = 'installing';
            render();
            localStorage.setItem(pendingKey, version);
            await window.__openSpeekInvoke('install_update', { version });
        } catch (error) {
            localStorage.removeItem(pendingKey);
            console.warn('Update failed:', error);
            notice = phase === 'downloading' ? 'Не удалось скачать обновление.' : 'Не удалось установить обновление.';
            phase = '';
            render();
        }
    });

    window.__openSpeekInvoke('update_state').then(state => {
        if (!receivedEvent) latest = state;
        const pending = localStorage.getItem(pendingKey);
        if (pending && pending === state.installedVersion) {
            localStorage.removeItem(pendingKey);
            installedVersion = state.installedVersion;
        }
        render();
    }).catch(error => console.error('Unable to read update state', error));
})();
