/**
 * AutoBackup v3 — Stateless OAuth 2.0 PKCE Broker (Cloudflare Worker)
 *
 * Keeps provider client_secrets out of the open-source app binary while storing ZERO user tokens.
 * Configure secrets via `wrangler secret put <KEY>`:
 *   DRIVE_CLIENT_ID, DRIVE_CLIENT_SECRET
 *   ONEDRIVE_CLIENT_ID, ONEDRIVE_CLIENT_SECRET
 *   DROPBOX_CLIENT_ID, DROPBOX_CLIENT_SECRET
 *   BOX_CLIENT_ID, BOX_CLIENT_SECRET
 *   PCLOUD_CLIENT_ID, PCLOUD_CLIENT_SECRET
 */

const PROVIDERS = {
  drive: {
    authUrl: "https://accounts.google.com/o/oauth2/v2/auth",
    tokenUrl: "https://oauth2.googleapis.com/token",
    scope: "https://www.googleapis.com/auth/drive",
    extra: { access_type: "offline", prompt: "consent" },
    envPrefix: "DRIVE",
  },
  onedrive: {
    authUrl: "https://login.microsoftonline.com/common/oauth2/v2.0/authorize",
    tokenUrl: "https://login.microsoftonline.com/common/oauth2/v2.0/token",
    scope: "Files.ReadWrite.All offline_access",
    extra: {},
    envPrefix: "ONEDRIVE",
  },
  dropbox: {
    authUrl: "https://www.dropbox.com/oauth2/authorize",
    tokenUrl: "https://api.dropboxapi.com/oauth2/token",
    scope: "",
    extra: { token_access_type: "offline" },
    envPrefix: "DROPBOX",
  },
  box: {
    authUrl: "https://account.box.com/api/oauth2/authorize",
    tokenUrl: "https://api.box.com/oauth2/token",
    scope: "",
    extra: {},
    envPrefix: "BOX",
  },
  pcloud: {
    authUrl: "https://my.pcloud.com/oauth2/authorize",
    tokenUrl: "https://api.pcloud.com/oauth2_token",
    scope: "",
    extra: {},
    envPrefix: "PCLOUD",
  },
};

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    const [, action, provider] = url.pathname.split("/");
    const spec = PROVIDERS[provider];

    if (!spec) {
      return new Response(JSON.stringify({ error: "Unsupported provider" }), {
        status: 404,
        headers: { "Content-Type": "application/json" },
      });
    }

    const clientId = env[`${spec.envPrefix}_CLIENT_ID`];
    const clientSecret = env[`${spec.envPrefix}_CLIENT_SECRET`];

    if (!clientId) {
      return new Response(JSON.stringify({ error: "Provider not configured on broker" }), {
        status: 503,
        headers: { "Content-Type": "application/json" },
      });
    }

    // 1. Redirect user to provider's OAuth screen with PKCE challenge
    if (action === "auth" && request.method === "GET") {
      const target = new URL(spec.authUrl);
      target.searchParams.set("response_type", "code");
      target.searchParams.set("client_id", clientId);
      target.searchParams.set("redirect_uri", url.searchParams.get("redirect_uri") || "");
      target.searchParams.set("state", url.searchParams.get("state") || "");
      target.searchParams.set("code_challenge", url.searchParams.get("code_challenge") || "");
      target.searchParams.set("code_challenge_method", "S256");
      if (spec.scope) target.searchParams.set("scope", spec.scope);
      for (const [k, v] of Object.entries(spec.extra)) {
        target.searchParams.set(k, v);
      }
      return Response.redirect(target.toString(), 302);
    }

    // 2. Stateless token exchange (never logged or persisted)
    if (action === "token" && request.method === "POST") {
      const body = await request.json();
      const form = new URLSearchParams({
        grant_type: "authorization_code",
        code: body.code || "",
        redirect_uri: body.redirect_uri || "",
        client_id: clientId,
        code_verifier: body.code_verifier || "",
      });
      if (clientSecret) {
        form.set("client_secret", clientSecret);
      }

      const upstream = await fetch(spec.tokenUrl, {
        method: "POST",
        headers: { "Content-Type": "application/x-www-form-urlencoded" },
        body: form.toString(),
      });

      return new Response(upstream.body, {
        status: upstream.status,
        headers: { "Content-Type": "application/json" },
      });
    }

    return new Response("Not Found", { status: 404 });
  },
};
