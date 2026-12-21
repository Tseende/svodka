import type { ReactNode } from 'react';
import '../public/static/style.css';
import '../public/static/studio.css';
export const metadata = { title: 'svodka' };

const initialAppearance = `(() => {
  const root = document.documentElement;
  root.dataset.platform = /Mac/.test(navigator.platform) ? 'macos' : 'desktop';
  let theme = matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
  try {
    const saved = localStorage.getItem('openspeek.theme') ?? localStorage.getItem('rmbot.theme');
    if (saved === 'dark' || saved === 'light') theme = saved;
  } catch {}
  root.dataset.theme = theme;
})();`;

export default function Layout({ children }: { children: ReactNode }) {
  return (
    <html lang="ru" suppressHydrationWarning>
      <head><script dangerouslySetInnerHTML={{ __html: initialAppearance }} /></head>
      <body>{children}</body>
    </html>
  );
}
