'use client';

import { useEffect, useRef, useState } from 'react';
import Image from 'next/image';
import { animate, motion, useMotionValue, useTransform } from 'motion/react';
import styles from './onboarding.module.css';

const storageKey = 'svodka.onboarding.complete';
const dotPitch = 22;
const pillWidth = 20;
// The Pagination dots demo specifies these overrides in dots.js.
const pageSpring = { type: 'spring', stiffness: 170, damping: 22 } as const;
const leadingSpring = { type: 'spring', stiffness: 520, damping: 34 } as const;
const trailingSpring = { type: 'spring', stiffness: 140, damping: 18 } as const;

const slides = [
  {
    title: 'От разговора к тексту',
    description: 'Звонки, файлы и диктовка превращаются в текст.',
    visual: 'voice',
    items: [],
  },
  {
    title: 'Работает на вашем компьютере',
    description: 'После загрузки моделей расшифровка и диктовка работают без интернета.',
    visual: 'local',
    items: [
      { title: 'GigaAM v4 + Silero VAD', size: '≈ 245 МБ', detail: 'Распознаёт речь. Загрузится при первом открытии Svodka.' },
      { title: 'Nemotron 3 Diarization', size: '≈ 107 МБ', detail: 'Разделяет голоса в файлах и звонках с тремя и более участниками. Загрузится, когда впервые потребуется.' },
    ],
  },
  {
    title: 'Отчёты и чат по встрече',
    description: 'Выберите локальную модель Ollama, OpenRouter или DeepSeek в настройках.',
    visual: 'ai',
    items: [
      { title: 'Отчёты по вашим шаблонам', detail: 'Создавайте свои шаблоны и заранее выбирайте, какие отчёты будут доступны для встреч.' },
      { title: 'Вопросы по встрече', detail: 'Уточняйте решения, задачи и детали разговора в чате.' },
    ],
  },
];

export default function Onboarding() {
  const dialog = useRef<HTMLDialogElement>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  const [step, setStep] = useState(0);
  const slide = slides[step];
  const last = step === slides.length - 1;

  useEffect(() => {
    const element = dialog.current;
    if (!element || localStorage.getItem(storageKey) === '1') return;
    element.showModal();
    return () => { if (element.open) element.close(); };
  }, []);

  useEffect(() => {
    if (dialog.current?.open) heading.current?.focus({ preventScroll: true });
  }, [step]);

  const previousStep = useRef(0);
  const position = useMotionValue(0);
  const leftEdge = useMotionValue((dotPitch - pillWidth) / 2);
  const rightEdge = useMotionValue((dotPitch + pillWidth) / 2);
  const stripX = useTransform(position, value => `${-100 * value}%`);
  const indicatorWidth = useTransform(() => Math.max(8, rightEdge.get() - leftEdge.get()));

  useEffect(() => {
    const reduceMotion = window.matchMedia('(prefers-reduced-motion: reduce)');
    const movingRight = step > previousStep.current;
    previousStep.current = step;
    const center = dotPitch * (step + .5);
    const left = center - pillWidth / 2;
    const right = center + pillWidth / 2;

    if (reduceMotion.matches) {
      position.jump(step);
      leftEdge.jump(left);
      rightEdge.jump(right);
      return;
    }

    const animations = [
      animate(position, step, pageSpring),
      animate(leftEdge, left, movingRight ? trailingSpring : leadingSpring),
      animate(rightEdge, right, movingRight ? leadingSpring : trailingSpring),
    ];
    return () => animations.forEach(animation => animation.stop());
  }, [step, position, leftEdge, rightEdge]);

  function finish() {
    localStorage.setItem(storageKey, '1');
    dialog.current?.close();
  }

  return (
    <dialog ref={dialog} className={styles.dialog} aria-labelledby={`onboarding-title-${step}`}
      aria-describedby={`onboarding-description-${step}`} onCancel={event => { event.preventDefault(); finish(); }}>
      <div className={styles.viewport}>
        <motion.div className={styles.strip} style={{ x: stripX }}>
          {slides.map((page, index) => (
            <div className={styles.content} key={page.visual} inert={index !== step}>
              <Image className={styles.hero} src={`/static/onboarding/${page.visual}.webp`}
                width={384} height={384} alt="" loading="eager" />
              <h2 id={`onboarding-title-${index}`} tabIndex={-1} ref={index === step ? heading : null}>{page.title}</h2>
              <p id={`onboarding-description-${index}`} className={styles.description}>{page.description}</p>
              {page.items.length > 0 && (
                <ul className={styles.items}>
                  {page.items.map(item => (
                    <li key={item.title}>
                      <div className={styles.itemTitle}>
                        <strong>{item.title}</strong>
                        {'size' in item && <span>{item.size}</span>}
                      </div>
                      <p>{item.detail}</p>
                    </li>
                  ))}
                </ul>
              )}
            </div>
          ))}
        </motion.div>
      </div>
      <footer className={styles.actions}>
        <nav className={styles.steps} aria-label="Шаги знакомства со Svodka">
          <motion.span className={styles.indicator} style={{ x: leftEdge, width: indicatorWidth }} aria-hidden="true" />
          {slides.map(({ visual, title }, index) => (
            <button type="button" key={visual} aria-label={title} aria-current={step === index ? 'step' : undefined}
              onClick={() => setStep(index)} />
          ))}
        </nav>
        <button type="button" className={`btn btn-primary ${styles.primary}`}
          onClick={last ? finish : () => setStep(step + 1)}>
          {last ? 'Готово' : 'Далее'}
        </button>
        <div className={styles.secondary}>
          {step > 0 && <button type="button" className="btn btn-quiet" onClick={() => setStep(step - 1)}>Назад</button>}
          {last
            ? <button type="button" className="btn btn-quiet" onClick={() => {
                finish();
                document.getElementById('openSettings')?.click();
              }}>Открыть настройки</button>
            : <button type="button" className="btn btn-quiet" onClick={finish}>Пропустить</button>}
        </div>
      </footer>
    </dialog>
  );
}
