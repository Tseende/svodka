'use client';

/** Adapted from DesignBookmark’s Command button (designbookmark.com/motion), MIT. */
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { motion, useMotionValue, useReducedMotion, useSpring } from 'motion/react';

const PRESS = { stiffness: 520, damping: 34, mass: 0.6 };
const OPEN = { type: 'spring', stiffness: 300, damping: 28 } as const;
const SWAP = { duration: 0.18, ease: [0.23, 1, 0.32, 1] } as const;
const INSTANT = { duration: 0 };
const EMPTY_SEARCH_TIMEOUT_MS = 5_000;

type Props = {
  header: HTMLElement;
  region: HTMLElement;
  onQueryChange: (query: string, immediate: boolean) => void;
};

function SearchIcon() {
  return <svg className="icon" aria-hidden="true"><use href="#i-search" /></svg>;
}

export default function CommandButton({ header, region, onQueryChange }: Props) {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState('');
  const [composing, setComposing] = useState(false);
  const [mac, setMac] = useState(false);
  const [held, setHeld] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  const input = useRef<HTMLInputElement>(null);
  const restoreFocus = useRef(false);
  const reducedMotion = useReducedMotion();
  const pressTarget = useMotionValue(1);
  const scale = useSpring(pressTarget, PRESS);

  useEffect(() => {
    setMac(/Mac/i.test(navigator.platform));
  }, []);

  useLayoutEffect(() => {
    if (open) input.current?.focus({ preventScroll: true });
    else if (restoreFocus.current) trigger.current?.focus({ preventScroll: true });
    restoreFocus.current = false;
  }, [open]);

  const close = useCallback((returnFocus: boolean) => {
    restoreFocus.current = returnFocus;
    setOpen(false);
    setComposing(false);
    if (query) {
      setQuery('');
      onQueryChange('', true);
    }
  }, [query, onQueryChange]);

  useEffect(() => {
    if (!open || query || composing) return;
    const timeout = window.setTimeout(() => {
      close(input.current?.parentElement?.contains(document.activeElement) ?? false);
    }, EMPTY_SEARCH_TIMEOUT_MS);
    return () => window.clearTimeout(timeout);
  }, [open, query, composing, close]);

  useEffect(() => {
    const containsTarget = (target: EventTarget | null) =>
      target instanceof Node && (header.contains(target) || region.contains(target));
    const press = (down: boolean) => {
      setHeld(down);
      pressTarget.set(down && !reducedMotion ? 0.97 : 1);
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing) return;
      if (open && event.key === 'Escape' && containsTarget(event.target)) {
        event.preventDefault();
        close(true);
      }
      const modifier = mac ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey;
      if (!modifier || event.altKey || event.shiftKey || (event.code !== 'KeyK' && event.key.toLowerCase() !== 'k')) return;
      event.preventDefault();
      if (event.repeat) return;
      if (open) {
        input.current?.focus({ preventScroll: true });
        return;
      }
      if (region.inert || region.hidden) document.getElementById('navCollapse')?.click();
      press(true);
      setOpen(true);
    };
    const onKeyUp = (event: KeyboardEvent) => {
      if (event.code === 'KeyK' || !(mac ? event.metaKey : event.ctrlKey)) press(false);
    };
    const onPointerDown = (event: PointerEvent) => {
      if (open && !containsTarget(event.target)) close(false);
    };
    const onFocusIn = (event: FocusEvent) => {
      if (open && !query && !containsTarget(event.target)) close(false);
    };
    const onBlur = () => press(false);

    window.addEventListener('keydown', onKeyDown);
    window.addEventListener('keyup', onKeyUp);
    window.addEventListener('blur', onBlur);
    document.addEventListener('pointerdown', onPointerDown);
    document.addEventListener('focusin', onFocusIn);
    return () => {
      window.removeEventListener('keydown', onKeyDown);
      window.removeEventListener('keyup', onKeyUp);
      window.removeEventListener('blur', onBlur);
      document.removeEventListener('pointerdown', onPointerDown);
      document.removeEventListener('focusin', onFocusIn);
    };
  }, [open, query, mac, header, region, close, pressTarget, reducedMotion]);

  useEffect(() => {
    if (!open) return;
    const observer = new MutationObserver(() => {
      if (header.hidden) close(false);
    });
    observer.observe(header, { attributes: true, attributeFilter: ['hidden'] });
    return () => observer.disconnect();
  }, [open, header, close]);

  const layer = (visible: boolean) => ({
    opacity: visible ? 1 : 0,
    filter: visible || reducedMotion ? 'blur(0px)' : 'blur(4px)',
    transition: reducedMotion ? INSTANT : { ...SWAP, delay: visible ? 0.06 : 0 },
  });

  return (
    <motion.div
      className="history-command"
      data-open={open}
      data-held={held || undefined}
      layout
      transition={{ layout: reducedMotion ? INSTANT : OPEN }}
      style={{ scale, width: open ? '100%' : 36 }}
    >
      <motion.button
        ref={trigger}
        type="button"
        id="historySearchToggle"
        className="history-command-trigger"
        title={`Поиск по истории (${mac ? '⌘K' : 'Ctrl+K'})`}
        aria-label="Поиск по истории"
        aria-keyshortcuts={mac ? 'Meta+K' : 'Control+K'}
        aria-expanded={open}
        aria-controls="historyCommandField"
        inert={open}
        initial={false}
        animate={layer(!open)}
        onClick={() => setOpen(true)}
        onPointerDown={() => pressTarget.set(reducedMotion ? 1 : 0.97)}
        onPointerUp={() => pressTarget.set(1)}
        onPointerLeave={() => pressTarget.set(1)}
        onPointerCancel={() => pressTarget.set(1)}
      >
        <SearchIcon />
      </motion.button>
      <motion.div id="historyCommandField" className="history-command-field" role="search" aria-label="История транскриптов"
        inert={!open} initial={false} animate={layer(open)}>
        <SearchIcon />
        <input
          ref={input}
          id="historySearch"
          type="search"
          placeholder="Найти в истории"
          aria-label="Поиск по названию, отчёту и расшифровке"
          autoComplete="off"
          spellCheck={false}
          value={query}
          onCompositionStart={() => setComposing(true)}
          onCompositionEnd={() => setComposing(false)}
          onChange={event => {
            const next = event.target.value;
            setQuery(next);
            onQueryChange(next, false);
          }}
          onKeyDown={event => {
            if (event.key === 'Enter' && !event.nativeEvent.isComposing) {
              event.preventDefault();
              onQueryChange(query, true);
            }
          }}
        />
        <button type="button" className="history-command-escape" aria-label="Закрыть поиск"
          onClick={() => close(true)}>
          <kbd>Esc</kbd>
        </button>
      </motion.div>
    </motion.div>
  );
}
