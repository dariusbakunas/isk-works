// Shared bits for the demo scripts: where the demo stack lives, who logs in,
// and a tiny cookie-carrying API client. See demo/README.md.

export const API_URL = process.env.DEMO_API_URL ?? "http://127.0.0.1:8094";
export const WEB_URL = process.env.DEMO_WEB_URL ?? "http://127.0.0.1:5184";

// A made-up login. The id is in EVE's NPC-agent range, so it can never be a
// real capsuleer.
export const DEMO_LOGIN = { characterId: 3_019_999, characterName: "Demo Industries" };

export const JITA = { regionId: 10000002, locationId: 60003760 };

export class ApiError extends Error {
  constructor(method, path, status, body) {
    super(`${method} ${path} -> ${status}: ${body.slice(0, 600)}`);
    this.status = status;
    this.body = body;
  }
}

export async function login() {
  const response = await fetch(`${API_URL}/api/auth/dev/login`, {
    method: "POST",
    headers: { "content-type": "application/json", origin: WEB_URL },
    body: JSON.stringify(DEMO_LOGIN),
  });
  if (response.status === 404) {
    throw new Error(
      `${API_URL} has no dev login. Start the API with the dev-auth feature and ISKWORKS_DEV_AUTH=1 (see demo/README.md).`,
    );
  }
  if (!response.ok) throw new ApiError("POST", "/api/auth/dev/login", response.status, await response.text());
  const cookie = response.headers.getSetCookie().map((value) => value.split(";")[0]).join("; ");

  async function api(method, path, body) {
    const response = await fetch(`${API_URL}${path}`, {
      method,
      headers: { cookie, origin: WEB_URL, ...(body === undefined ? {} : { "content-type": "application/json" }) },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
    const text = await response.text();
    if (!response.ok) throw new ApiError(method, path, response.status, text);
    return text ? JSON.parse(text) : null;
  }

  return {
    cookie,
    get: (path) => api("GET", path),
    post: (path, body) => api("POST", path, body),
    put: (path, body) => api("PUT", path, body),
    patch: (path, body) => api("PATCH", path, body),
    delete: (path) => api("DELETE", path),
  };
}

export const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
