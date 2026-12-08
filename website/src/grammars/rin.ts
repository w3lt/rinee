import type { ShikiConfig } from 'astro';
import grammar from './rin.tmLanguage.json';

type Grammar = NonNullable<ShikiConfig['langs']>[number];

/** Rin's TextMate grammar, for Shiki. TypeScript infers a JSON file's type
 * from its values, which a grammar's optional fields don't fit, so it is
 * given its type here, where it is read. */
export const rin = grammar as unknown as Grammar;
