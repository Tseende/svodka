'use client';

import { useEffect, useRef } from 'react';

const WORDMARK = 'svodka';
const LABELS = ['запись', 'текст', 'итоги'];
const MELT_MS = 1050;
const HOLD_MS = 1600;

export default function SvodkaWordmark() {
  const layers = useRef<HTMLSpanElement>(null);
  const front = useRef<HTMLSpanElement>(null);
  const back = useRef<HTMLSpanElement>(null);
  const frame = useRef(0);
  const hold = useRef(0);
  const nextLabel = useRef(0);

  useEffect(() => () => {
    cancelAnimationFrame(frame.current);
    window.clearTimeout(hold.current);
  }, []);

  function play() {
    const box = layers.current;
    const from = front.current;
    const to = back.current;
    if (!box || !from || !to || frame.current || hold.current) return;

    const label = LABELS[nextLabel.current];
    nextLabel.current = (nextLabel.current + 1) % LABELS.length;
    const reducedMotion = matchMedia('(prefers-reduced-motion: reduce)');

    // Goo morph fuses two blurred layers. Scale the blur to the wordmark size.
    function paint(layer: HTMLElement, visibility: number) {
      layer.style.opacity = String(visibility ** 0.4);
      layer.style.filter = `blur(${Math.min(3 / visibility - 3, 32)}px)`;
    }

    const melt = (word: string, done?: () => void) => {
      const finish = () => {
        from.textContent = word;
        from.removeAttribute('style');
        to.textContent = '';
        to.removeAttribute('style');
        box.classList.remove('is-melting');
        frame.current = 0;
        done?.();
      };

      if (reducedMotion.matches) {
        finish();
        return;
      }

      to.textContent = word;
      box.classList.add('is-melting');
      paint(to, 0);
      const start = performance.now();
      const draw = (now: number) => {
        const progress = Math.min(1, (now - start) / MELT_MS);
        if (progress === 1 || reducedMotion.matches) {
          finish();
          return;
        }
        // The reference uses smoothstep over 1.05 seconds and no spring preset.
        const visible = progress * progress * (3 - 2 * progress);
        paint(from, 1 - visible);
        paint(to, visible);
        frame.current = requestAnimationFrame(draw);
      };
      frame.current = requestAnimationFrame(draw);
    };

    melt(label, () => {
      hold.current = window.setTimeout(() => {
        hold.current = 0;
        melt(WORDMARK);
      }, HOLD_MS);
    });
  }

  return (
    <button type="button" className="sidebar-wordmark" aria-label="svodka" onClick={play}>
      <svg className="icon-sprite" aria-hidden="true" focusable="false">
        <filter id="svodka-melt">
          <feComponentTransfer>
            <feFuncA type="linear" slope="255" intercept="-140" />
          </feComponentTransfer>
        </filter>
      </svg>
      <span ref={layers} className="wordmark-layers" aria-hidden="true">
        {[WORDMARK, ...LABELS].map(word => (
          <span key={word} className="wordmark-measure">{word}</span>
        ))}
        <span ref={front}>{WORDMARK}</span>
        <span ref={back} />
      </span>
    </button>
  );
}
