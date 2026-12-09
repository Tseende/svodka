const THEME_STORAGE_KEY = 'openspeek.theme';
const systemDarkTheme = window.matchMedia('(prefers-color-scheme: dark)');
const themeOptions = document.querySelectorAll('input[name="settingsTheme"]');

function getPreferredTheme() {
    try {
        const stored = localStorage.getItem(THEME_STORAGE_KEY) ?? localStorage.getItem('rmbot.theme');
        if (stored === 'dark' || stored === 'light') return stored;
    } catch {}
    return 'system';
}

function resolveTheme(preference) {
    if (preference !== 'system') return preference;
    return systemDarkTheme.matches ? 'dark' : 'light';
}

function applyTheme(preference) {
    document.documentElement.dataset.theme = resolveTheme(preference);
    for (const option of themeOptions) option.checked = option.value === preference;
    window.__openSpeekInvoke?.('sync_window_theme', {
        dark: preference === 'system' ? null : preference === 'dark',
    })
        .catch(error => console.warn('Could not sync window appearance:', error));
}

function setThemePreference(theme) {
    localStorage.setItem(THEME_STORAGE_KEY, theme);
    applyTheme(theme);
}

function initThemeSettings() {
    for (const option of themeOptions) {
        option.addEventListener('change', () => setThemePreference(option.value));
        option.disabled = false;
    }
}

systemDarkTheme.addEventListener('change', () => {
    if (getPreferredTheme() === 'system') {
        document.documentElement.dataset.theme = resolveTheme('system');
    }
});

window.addEventListener('storage', event => {
    if (event.key === THEME_STORAGE_KEY || event.key === 'rmbot.theme' || event.key === null) {
        applyTheme(getPreferredTheme());
    }
});
