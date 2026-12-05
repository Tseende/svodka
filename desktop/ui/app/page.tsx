import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { Desktop } from './shell';
export default function Page() {
  const html = readFileSync(join(process.cwd(), 'app/legacy.html'), 'utf8');
  return <Desktop html={html} />;
}
