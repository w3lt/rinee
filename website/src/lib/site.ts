/** Links the site's own pages share. */

export const repo = 'https://github.com/w3lt/rinee';

/** `path` on this site, under the base it is served from. */
export function url(path: string): string {
	return `${import.meta.env.BASE_URL.replace(/\/$/, '')}/${path}`;
}

/** The newest release's files: their names carry no version, so these
 * links never need updating. */
const latest = `${repo}/releases/latest/download`;

export const downloads = {
	mac: `${latest}/rinee-aarch64-apple-darwin.tar.gz`,
	windowsX64: `${latest}/rinee-x86_64-pc-windows-msvc-setup.exe`,
	windowsArm: `${latest}/rinee-aarch64-pc-windows-msvc-setup.exe`,
};

export const homebrew = 'brew install --cask w3lt/chest/rinee';
