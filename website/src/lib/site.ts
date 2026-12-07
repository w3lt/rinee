/** Links the site's own pages share. */

export const repo = 'https://github.com/w3lt/rinee';

/** `path` on this site, under the base it is served from. */
export function url(path: string): string {
	return `${import.meta.env.BASE_URL.replace(/\/$/, '')}/${path}`;
}
