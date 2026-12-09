const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');

const themeScript = fs.readFileSync('public/static/modules/theme.js', 'utf8');
const layout = fs.readFileSync('app/layout.tsx', 'utf8');
const initialAppearance = layout.match(/const initialAppearance = `([\s\S]*?)`;/)[1];
const themeKey = 'openspeek.theme';

function createWindow(preferences, systemDark, hasSettings = false) {
    const listeners = new Map();
    const nativeThemes = [];
    const options = ['system', 'light', 'dark'].map(value => ({
        value,
        checked: false,
        disabled: true,
        addEventListener(event, callback) {
            this[event] = callback;
        },
    }));
    const root = { dataset: {} };
    const query = {
        matches: systemDark,
        addEventListener(event, callback) {
            listeners.set(event, callback);
        },
    };
    const matchMedia = media => {
        assert.equal(media, '(prefers-color-scheme: dark)');
        return query;
    };
    const context = vm.createContext({
        document: { documentElement: root, querySelectorAll: () => hasSettings ? options : [] },
        navigator: { platform: 'MacIntel' },
        localStorage: {
            getItem: key => preferences.get(key) ?? null,
            setItem: (key, value) => preferences.set(key, value),
        },
        matchMedia,
        window: {
            matchMedia,
            addEventListener: (event, callback) => listeners.set(event, callback),
            __openSpeekInvoke: async (command, { dark }) => {
                assert.equal(command, 'sync_window_theme');
                nativeThemes.push(dark);
            },
        },
    });
    vm.runInContext(initialAppearance, context);
    const firstTheme = root.dataset.theme;
    vm.runInContext(themeScript, context);
    if (hasSettings) vm.runInContext('initThemeSettings()', context);
    vm.runInContext('applyTheme(getPreferredTheme())', context);

    return {
        firstTheme,
        root,
        nativeThemes,
        selectedTheme() {
            const selected = options.filter(option => option.checked);
            assert.equal(selected.length, 1);
            return selected[0].value;
        },
        chooseTheme(value) {
            const option = options.find(option => option.value === value);
            assert.equal(option.disabled, false);
            option.checked = true;
            option.change();
        },
        updateFromStorage: key => listeners.get('storage')({ key }),
        setSystemTheme(dark) {
            query.matches = dark;
            listeners.get('change')();
        },
    };
}

test('defaults to the system appearance on first paint and follows changes', () => {
    for (const dark of [false, true]) {
        const preferences = new Map();
        const app = createWindow(preferences, dark, true);
        assert.equal(app.firstTheme, dark ? 'dark' : 'light');
        assert.equal(app.selectedTheme(), 'system');
        assert.equal(app.root.dataset.theme, app.firstTheme);
        assert.deepEqual(app.nativeThemes, [null]);
        app.setSystemTheme(!dark);
        assert.equal(app.root.dataset.theme, dark ? 'light' : 'dark');
        assert.equal(app.selectedTheme(), 'system');
        assert.equal(preferences.has(themeKey), false);
    }
});

test('shares the saved preference across windows and keeps it across restarts', () => {
    const preferences = new Map();
    const main = createWindow(preferences, true);
    const settings = createWindow(preferences, true, true);
    settings.chooseTheme('dark');
    assert.equal(settings.root.dataset.theme, 'dark');
    assert.equal(settings.selectedTheme(), 'dark');
    assert.equal(settings.nativeThemes.at(-1), true);
    settings.chooseTheme('light');
    main.updateFromStorage(themeKey);
    for (const window of [main, settings]) {
        assert.equal(window.root.dataset.theme, 'light');
        assert.equal(window.nativeThemes.at(-1), false);
        window.setSystemTheme(false);
        window.setSystemTheme(true);
        assert.equal(window.root.dataset.theme, 'light');
    }
    assert.equal(createWindow(preferences, true).firstTheme, 'light');
    assert.equal(settings.selectedTheme(), 'light');

    settings.chooseTheme('system');
    main.updateFromStorage(themeKey);
    assert.equal(preferences.get(themeKey), 'system');
    for (const window of [main, settings]) {
        assert.equal(window.nativeThemes.at(-1), null);
        assert.equal(window.root.dataset.theme, 'dark');
        window.setSystemTheme(false);
        assert.equal(window.root.dataset.theme, 'light');
    }
    assert.equal(settings.selectedTheme(), 'system');
    assert.equal(createWindow(preferences, true, true).selectedTheme(), 'system');
});

test('preserves a legacy explicit theme and falls back to system for an invalid value', () => {
    const preferences = new Map([['rmbot.theme', 'dark']]);
    const app = createWindow(preferences, false, true);
    assert.equal(app.firstTheme, 'dark');
    assert.equal(app.selectedTheme(), 'dark');
    assert.deepEqual(app.nativeThemes, [true]);

    preferences.set(themeKey, 'invalid');
    app.updateFromStorage(themeKey);
    assert.equal(app.selectedTheme(), 'system');
    assert.equal(app.root.dataset.theme, 'light');
});
