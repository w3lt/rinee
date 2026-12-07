// @ts-check
import { defineConfig } from 'astro/config';
import starlight from '@astrojs/starlight';
import rin from './src/grammars/rin.tmLanguage.json' with { type: 'json' };

// Served from GitHub Pages at w3lt.github.io/rinee.
export default defineConfig({
	site: 'https://w3lt.github.io',
	base: '/rinee',
	integrations: [
		starlight({
			title: 'rinee',
			description: 'A lightweight editor for Rin documents, with live, in-place rendering and PDF export.',
			favicon: '/favicon.svg',
			logo: { src: './src/assets/logo.svg' },
			social: [{ icon: 'github', label: 'GitHub', href: 'https://github.com/w3lt/rinee' }],
			editLink: { baseUrl: 'https://github.com/w3lt/rinee/edit/main/website/' },
			customCss: ['./src/styles/tokens.css', './src/styles/docs.css'],
			expressiveCode: { shiki: { langs: [rin] } },
			sidebar: [
				{ label: 'Overview', slug: 'docs' },
				{ label: 'Getting started', items: [{ autogenerate: { directory: 'docs/getting-started' } }] },
				{ label: 'Rin manual', items: [{ autogenerate: { directory: 'docs/manual' } }] },
				{ label: 'Editor guide', items: [{ autogenerate: { directory: 'docs/editor' } }] },
				{ slug: 'docs/shortcuts' },
				{ slug: 'docs/errors' },
			],
		}),
	],
});
