// Backend auth is HTTP Basic (see web.rs's auth_middleware) — the browser's
// own native credential prompt works for it out of the box, but that's an
// ugly OS-chrome dialog with no way to style/brand it and no "invalid
// password" message, just a re-prompt loop. This module replaces that with
// a normal in-page login form: we still speak Basic Auth to the backend
// (no server changes needed), we just manage the Authorization header
// ourselves instead of letting the browser intercept a 401 and prompt.

const TOKEN_KEY = 'icm-dashboard-auth';

function hasStorage(): boolean {
	return typeof sessionStorage !== 'undefined';
}

/** The `Basic <base64>` token, or null if not logged in this tab session. */
export function getToken(): string | null {
	return hasStorage() ? sessionStorage.getItem(TOKEN_KEY) : null;
}

export function setCredentials(username: string, password: string): void {
	if (!hasStorage()) return;
	sessionStorage.setItem(TOKEN_KEY, btoa(`${username}:${password}`));
}

export function clearCredentials(): void {
	if (hasStorage()) sessionStorage.removeItem(TOKEN_KEY);
}

export function isLoggedIn(): boolean {
	return getToken() !== null;
}

/** Verify a token actually works against the backend (not just "present"). */
export async function verifyToken(token: string): Promise<boolean> {
	const res = await fetch('/api/topics', { headers: { Authorization: `Basic ${token}` } });
	return res.ok;
}

/** Where to send the user after login, from the `?redirect=` query value.
 *
 * That value comes straight from the URL, so anyone can craft a login link
 * carrying it. Assigning it to `window.location.href` unchecked ran a
 * `javascript:` URL in this page right after the credentials were stored
 * (it could read them back out of sessionStorage), and sent the user to any
 * external site. Only a location on this same origin is accepted; anything
 * else falls back to the dashboard root. Resolving through `URL` rather
 * than testing for a leading "/" also rejects "//host" and "/\host", which
 * browsers treat as another origin. */
export function safeRedirectTarget(raw: string | null, origin: string): string {
	if (!raw) return '/';
	try {
		const url = new URL(raw, origin);
		if (url.origin !== origin) return '/';
		const target = `${url.pathname}${url.search}${url.hash}`;
		// Security audit 0.11.7: "/.//host" resolves on this origin, but its
		// pathname is "//host", which the browser then reads as another
		// origin. Check the string that is actually navigated to.
		if (new URL(target, origin).origin !== origin) return '/';
		return target;
	} catch {
		return '/';
	}
}
