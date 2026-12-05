import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { Desktop } from '../shell';

export const metadata = { title: 'Настройки — svodka' };

export default function SettingsPage() {
  const app = join(process.cwd(), 'app');
  const main = readFileSync(join(app, 'legacy.html'), 'utf8');
  const icons = main.split('<!-- app-shell -->', 1)[0];
  const reportTypes = main.match(/<!-- report-type-options -->([\s\S]*?)<!-- \/report-type-options -->/)?.[1];
  if (!reportTypes) throw new Error('Missing built-in report types');
  const settings = readFileSync(join(app, 'settings.html'), 'utf8');
  return <Desktop html={icons + settings + `<div hidden>${reportTypes}</div>`} settingsWindow />;
}
