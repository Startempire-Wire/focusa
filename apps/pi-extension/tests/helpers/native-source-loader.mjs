import { registerHooks } from 'node:module';
import { existsSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
const sourceRoot = fileURLToPath(new URL('../../src/', import.meta.url));
registerHooks({
  resolve(specifier, context, nextResolve) {
    if (/^(typescript|esbuild|tsx|ts-node)(\/|$)/.test(specifier)) {
      throw new Error('Compiler/transpiler packages are prohibited in this native SDK proof');
    }
    try {
      return nextResolve(specifier, context);
    } catch (error) {
      if (specifier.endsWith('.js') && context.parentURL?.startsWith('file:')) {
        const candidate = new URL(specifier.slice(0, -3) + '.ts', context.parentURL);
        const path = fileURLToPath(candidate);
        if (path.startsWith(sourceRoot) && existsSync(path)) return nextResolve(candidate.href, context);
      }
      throw error;
    }
  },
});
