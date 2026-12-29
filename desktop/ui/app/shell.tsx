'use client';
import { useEffect, useMemo, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { emit, listen } from '@tauri-apps/api/event';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { createPortal } from 'react-dom';
import CommandButton from '../components/command-button';
import SvodkaWordmark from '../components/svodka-wordmark';
import Onboarding from './onboarding';
type BackendInfo = { baseUrl: string; token: string };
type DesktopWindow = Window & {
  __openSpeekInvoke?: typeof invoke;
  __openSpeekReportTemplatesChanged?: () => Promise<void>;
};
const scripts = ['preferences-migration.js','history-utils.js','spring.js','vendor/marked.umd.js', ...['icons','markdown','nav','theme','analysis-preferences','selects','input-tabs','call-participants','files','library','queue','review','prefs','voice-ribbon','meeting-player','chat','feed','chat-reply','recovery','results','settings','report-templates','call-voice'].map(x => `modules/${x}.js`), 'native.js', 'app.js', 'updates.js'];
const settingsScripts = ['preferences-migration.js', 'spring.js', 'vendor/marked.umd.js', ...['icons','markdown','theme','settings-switch','analysis-preferences','selects','prefs','settings','report-templates'].map(x => `modules/${x}.js`), 'settings-window.js', 'modules/native-settings.js','modules/library.js'];
let started = false;
const loadedScripts = new Set<string>();
function publishHistoryQuery(query: string, immediate: boolean) {
  document.dispatchEvent(new CustomEvent('history-query-changed', { detail: { query, immediate } }));
}
export function Desktop({ html, settingsWindow = false }: { html: string; settingsWindow?: boolean }) {
  const [error, setError] = useState('');
  const [attempt, setAttempt] = useState(0);
  const [ready, setReady] = useState(false);
  const [historySearch, setHistorySearch] = useState<{
    mount: HTMLElement;
    wordmark: HTMLElement;
    region: HTMLElement;
  } | null>(null);
  // Preserve the DOM nodes populated by the scripts and used as portal targets.
  const markup = useMemo(() => ({ __html: html }), [html]);
  const initialized = useRef(false);
  useEffect(() => {
    if (initialized.current || started) return;
    initialized.current = true; started = true;
    void (async () => {
      const info = await invoke<BackendInfo>('get_backend_info');
      const nativeFetch = window.fetch.bind(window);
      window.fetch = (input, init) => {
        const url = typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
        if (!url.startsWith('/api/')) return nativeFetch(input, init);
        const headers = new Headers(init?.headers || (input instanceof Request ? input.headers : undefined));
        headers.set('Authorization', `Bearer ${info.token}`);
        return nativeFetch(`${info.baseUrl}${url}`, { ...init, headers });
      };
      const w = window as DesktopWindow; w.__openSpeekInvoke = invoke;
      w.__openSpeekReportTemplatesChanged = () => emit('report-templates-changed').catch(console.warn);
      if (!settingsWindow) {
        await listen('report-templates-changed', () => document.dispatchEvent(new Event('report-templates-changed')));
        await listen('update-state', event => document.dispatchEvent(new CustomEvent('native-update-state', { detail: event.payload })));
      }
      for (const src of settingsWindow ? settingsScripts : scripts) {
        if (loadedScripts.has(src)) continue;
        await new Promise<void>((resolve, reject) => {
        const script = document.createElement('script'); script.src = `/static/${src}`;
        script.onload = () => { loadedScripts.add(src); resolve(); }; script.onerror = () => reject(new Error(`Не удалось загрузить ${src}`)); document.body.appendChild(script);
        });
      }
      if (settingsWindow) {
        await getCurrentWindow().onCloseRequested(event => {
          const hasChanges = document.querySelector('.settings-dirty:not([hidden])');
          if (hasChanges && !window.confirm('Закрыть настройки без сохранения изменений?')) {
            event.preventDefault();
          }
        });
        return;
      }
      await listen('dictation-toggle', () => document.dispatchEvent(new CustomEvent('native-dictation-toggle')));
      await listen<string>('dictation-paste-result', event => {
        const status = document.getElementById('nativeDictationStatus');
        if (status) status.textContent = event.payload === 'pasted' ? 'Диктовка вставлена и скопирована' : event.payload === 'permission' ? 'Диктовка скопирована. Для вставки разрешите svodka управлять компьютером в настройках macOS → Конфиденциальность и безопасность → Универсальный доступ.' : 'Диктовка скопирована. Вставить текст не удалось.';
      });
      window.dispatchEvent(new Event('load'));
      const mount = document.getElementById('historyCommandMount');
      const region = document.getElementById('recentTranscripts');
      const wordmark = document.getElementById('wordmarkMount');
      if (mount && region && wordmark) setHistorySearch({ mount, region, wordmark });
      setReady(true);
    })().catch(e => { started = false; initialized.current = false; setError(String(e)); });
  }, [attempt, settingsWindow]);
  return <>{error && <p role="alert">Не удалось запустить svodka: {error} <button type="button" onClick={() => { setError(''); setAttempt(n => n + 1); }}>Повторить</button></p>}<div dangerouslySetInnerHTML={markup} />
    {!settingsWindow && ready && <Onboarding />}
    {historySearch && createPortal(<SvodkaWordmark />, historySearch.wordmark)}
    {historySearch && createPortal(
      <>
        <CommandButton header={historySearch.mount} region={historySearch.region} onQueryChange={publishHistoryQuery} />
        <button type="button" className="icon-button history-order" aria-label="Сначала старые встречи" title="Сначала старые встречи"
          onClick={event => {
            const button = event.currentTarget;
            const oldest = button.classList.toggle('oldest');
            button.title = oldest ? 'Сначала новые встречи' : 'Сначала старые встречи';
            button.setAttribute('aria-label', button.title);
            document.dispatchEvent(new CustomEvent('history-order', { detail: { oldest } }));
          }}>
          <svg className="icon" aria-hidden="true"><use href="#i-sort" /></svg>
        </button>
      </>,
      historySearch.mount,
    )}
  </>;
}
