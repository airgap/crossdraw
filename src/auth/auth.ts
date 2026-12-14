/**
 * OAuth 2.0 client for Lyku identity provider.
 *
 * Flow: Authorization Code with PKCE
 * 1. Generate code_verifier + code_challenge
 * 2. Redirect to Lyku /authorize
 * 3. Receive callback with authorization code
 * 4. Exchange code for JWT access_token + refresh_token
 * 5. Store tokens in localStorage
 *
 * @module auth/auth
 */

// ── Types ──

export interface AuthUser {
  id: string
  displayName: string
  email: string
  avatarUrl: string | null
}

export interface AuthSession {
  user: AuthUser
  accessToken: string
  refreshToken: string
  expiresAt: number // epoch ms
}

export interface AuthConfig {
  /** Lyku API base URL */
  apiBaseUrl: string
  /** Lyku OAuth authorize URL (e.g. https://api.lyku.org/oauth-authorize) */
  authorizeUrl: string
  /** Lyku token endpoint (e.g. https://api.lyku.org/oauth-token) */
  tokenUrl: string
  /** Lyku userinfo endpoint (e.g. https://api.lyku.org/oauth-userinfo) */
  userinfoUrl: string
  /** OAuth client ID registered with Lyku */
  clientId: string
  /** Redirect URI (e.g. http://localhost:5173/auth/callback) */
  redirectUri: string
  /** OAuth scopes */
  scopes: string[]
}

// ── Storage ──

const STORAGE_KEY = 'crossdraw:auth-session'
const VERIFIER_KEY = 'crossdraw:auth-verifier'
const CONFIG_KEY = 'crossdraw:auth-config'

/** localStorage key holding the session (watched for cross-tab account changes). */
export const AUTH_SESSION_STORAGE_KEY = STORAGE_KEY
/** Dispatched on `window` whenever the signed-in session changes. */
export const AUTH_CHANGED_EVENT = 'crossdraw:auth-changed'

function notifyAuthChanged(): void {
  if (typeof window !== 'undefined' && typeof window.dispatchEvent === 'function') {
    window.dispatchEvent(new Event(AUTH_CHANGED_EVENT))
  }
}

// ── Default config ──

const DEFAULT_CONFIG: AuthConfig = {
  apiBaseUrl: 'https://api.lyku.org',
  authorizeUrl: 'https://api.lyku.org/oauth-authorize',
  tokenUrl: 'https://api.lyku.org/oauth-token',
  userinfoUrl: 'https://api.lyku.org/oauth-userinfo',
  clientId: 'crossdraw',
  redirectUri: typeof window !== 'undefined' ? `${window.location.origin}/auth/callback` : '',
  scopes: ['openid', 'profile', 'email'],
}

let config: AuthConfig = DEFAULT_CONFIG

/** Load saved config overrides from localStorage. */
function loadConfig(): AuthConfig {
  if (typeof localStorage === 'undefined') return DEFAULT_CONFIG
  // Clear any stale config that pointed to wrong domain (lyku.app)
  try {
    const raw = localStorage.getItem(CONFIG_KEY)
    if (raw) {
      const saved = JSON.parse(raw) as Partial<AuthConfig>
      if (
        saved.authorizeUrl?.includes('lyku.app') ||
        saved.tokenUrl?.includes('lyku.app') ||
        saved.userinfoUrl?.includes('lyku.app')
      ) {
        localStorage.removeItem(CONFIG_KEY)
        return DEFAULT_CONFIG
      }
      // Only allow non-URL overrides (clientId, redirectUri, scopes)
      return {
        ...DEFAULT_CONFIG,
        clientId: saved.clientId ?? DEFAULT_CONFIG.clientId,
        redirectUri: saved.redirectUri ?? DEFAULT_CONFIG.redirectUri,
        scopes: saved.scopes ?? DEFAULT_CONFIG.scopes,
      }
    }
  } catch {
    /* ignore */
  }
  return DEFAULT_CONFIG
}

config = loadConfig()

export function getAuthConfig(): AuthConfig {
  return config
}

export function setAuthConfig(overrides: Partial<AuthConfig>): void {
  config = { ...config, ...overrides }
  // Only persist non-URL overrides to avoid stale domain issues
  const persistable: Partial<AuthConfig> = {}
  if (overrides.clientId) persistable.clientId = overrides.clientId
  if (overrides.redirectUri) persistable.redirectUri = overrides.redirectUri
  if (overrides.scopes) persistable.scopes = overrides.scopes
  if (typeof localStorage !== 'undefined' && Object.keys(persistable).length > 0) {
    try {
      localStorage.setItem(CONFIG_KEY, JSON.stringify(persistable))
    } catch {
      /* ignore */
    }
  }
}

// ── PKCE helpers ──

function generateCodeVerifier(): string {
  const array = new Uint8Array(32)
  crypto.getRandomValues(array)
  return base64UrlEncode(array)
}

async function generateCodeChallenge(verifier: string): Promise<string> {
  const encoder = new TextEncoder()
  const data = encoder.encode(verifier)
  const hash = await crypto.subtle.digest('SHA-256', data)
  return base64UrlEncode(new Uint8Array(hash))
}

function base64UrlEncode(buffer: Uint8Array): string {
  let binary = ''
  for (const byte of buffer) {
    binary += String.fromCharCode(byte)
  }
  return btoa(binary).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '')
}

// ── Session state ──

let currentSession: AuthSession | null = null
/** Shared refresh so concurrent callers don't spend a rotating refresh token twice. */
let refreshInFlight: Promise<AuthSession | null> | null = null

function loadSession(): AuthSession | null {
  if (typeof localStorage === 'undefined') return null
  try {
    const raw = localStorage.getItem(STORAGE_KEY)
    if (!raw) return null
    const session = JSON.parse(raw) as AuthSession
    // Check if expired (with 60s buffer)
    if (session.expiresAt < Date.now() + 60_000) {
      // Token expired — caller should try refresh
      return session
    }
    return session
  } catch {
    return null
  }
}

function saveSession(session: AuthSession | null): void {
  if (typeof localStorage === 'undefined') return
  try {
    if (session) {
      localStorage.setItem(STORAGE_KEY, JSON.stringify(session))
    } else {
      localStorage.removeItem(STORAGE_KEY)
    }
  } catch {
    /* ignore */
  }
}

currentSession = loadSession()

// Another tab can log in, out, or switch accounts; follow it so requests here never
// keep using an identity the user has left.
if (typeof window !== 'undefined' && typeof window.addEventListener === 'function') {
  window.addEventListener('storage', (event: StorageEvent) => {
    if (event.key !== null && event.key !== STORAGE_KEY) return
    const next = loadSession()
    if (
      next?.accessToken === currentSession?.accessToken &&
      next?.user.id === currentSession?.user.id &&
      next?.user.email === currentSession?.user.email
    )
      return
    currentSession = next
    refreshInFlight = null
    notifyAuthChanged()
  })
}

// ── Public API ──

/** Get the current authenticated session, or null if not logged in. */
export function getSession(): AuthSession | null {
  return currentSession
}

/** Get the current user, or null if not logged in. */
export function getCurrentUser(): AuthUser | null {
  return currentSession?.user ?? null
}

/** Get the current access token, or null. */
export function getAccessToken(): string | null {
  return currentSession?.accessToken ?? null
}

/** Check if the user is currently authenticated. */
export function isAuthenticated(): boolean {
  return currentSession !== null && currentSession.expiresAt > Date.now()
}

/**
 * Initiate the OAuth login flow.
 * Redirects the browser to the Lyku authorization page.
 */
export async function login(): Promise<void> {
  const verifier = generateCodeVerifier()
  const challenge = await generateCodeChallenge(verifier)

  // Store verifier for the callback
  if (typeof localStorage !== 'undefined') {
    localStorage.setItem(VERIFIER_KEY, verifier)
  }

  const params = new URLSearchParams({
    response_type: 'code',
    client_id: config.clientId,
    redirect_uri: config.redirectUri,
    scope: config.scopes.join(' '),
    code_challenge: challenge,
    code_challenge_method: 'S256',
    state: crypto.randomUUID(),
  })

  window.location.href = `${config.authorizeUrl}?${params.toString()}`
}

/**
 * Handle the OAuth callback.
 * Call this when the user is redirected back with an authorization code.
 */
export async function handleCallback(code: string): Promise<AuthSession> {
  const verifier = typeof localStorage !== 'undefined' ? localStorage.getItem(VERIFIER_KEY) : null
  if (!verifier) throw new Error('Missing PKCE verifier — login flow was not started')

  // Exchange code for tokens
  const tokenResponse = await fetch(config.tokenUrl, {
    method: 'POST',
    headers: { 'Content-Type': 'application/x-www-form-urlencoded' },
    body: new URLSearchParams({
      grant_type: 'authorization_code',
      code,
      redirect_uri: config.redirectUri,
      client_id: config.clientId,
      code_verifier: verifier,
    }),
  })

  if (!tokenResponse.ok) {
    const body = await tokenResponse.text()
    throw new Error(`Token exchange failed: ${tokenResponse.status} ${body}`)
  }

  const tokenData = (await tokenResponse.json()) as {
    access_token: string
    refresh_token: string
    expires_in: number
    token_type: string
  }

  // Clean up verifier
  if (typeof localStorage !== 'undefined') {
    localStorage.removeItem(VERIFIER_KEY)
  }

  // Fetch user info
  const user = await fetchUserInfo(tokenData.access_token)

  const session: AuthSession = {
    user,
    accessToken: tokenData.access_token,
    refreshToken: tokenData.refresh_token,
    expiresAt: Date.now() + tokenData.expires_in * 1000,
  }

  currentSession = session
  saveSession(session)
  refreshInFlight = null
  notifyAuthChanged()
  return session
}

/** Refresh the access token using the refresh token. */
export function refreshToken(): Promise<AuthSession | null> {
  if (!currentSession?.refreshToken) return Promise.resolve(null)
  if (refreshInFlight) return refreshInFlight
  const started = currentSession
  const run = withRefreshLock(() => refreshSession(started)).finally(() => {
    if (refreshInFlight === run) refreshInFlight = null
  })
  refreshInFlight = run
  return run
}

/** Exact account comparison: ids when either side has one, otherwise emails. */
function sameAccount(a: AuthUser, b: AuthUser): boolean {
  return a.id || b.id ? a.id === b.id : a.email === b.email
}

/**
 * Tabs share one session in localStorage, and the server rotates refresh tokens, so only
 * one tab may spend a refresh token at a time. Web Locks serialize refreshes across tabs;
 * without them, the storage re-check in refreshSession is the only (best-effort) guard.
 */
async function withRefreshLock<T>(work: () => Promise<T>): Promise<T> {
  const locks = typeof navigator !== 'undefined' ? navigator.locks : undefined
  return locks ? await locks.request('crossdraw:auth-refresh', work) : work()
}

function refreshedByAnotherTab(started: AuthSession): AuthSession | null {
  return currentSession && sameAccount(started.user, currentSession.user) && currentSession.expiresAt > Date.now()
    ? currentSession
    : null
}

/**
 * Follow a session another tab stored after `started` was loaded here.
 * Returns undefined when storage still holds `started`, so this tab must refresh itself.
 */
function followStoredSession(started: AuthSession): AuthSession | null | undefined {
  if (currentSession !== started) return refreshedByAnotherTab(started)
  const stored = loadSession()
  if (stored && stored.accessToken === started.accessToken && stored.refreshToken === started.refreshToken)
    return undefined
  // Another tab refreshed, logged out or switched accounts. Adopt its state rather than
  // logging out (which would clear the shared session and sign that tab out too).
  currentSession = stored
  notifyAuthChanged()
  return stored && sameAccount(stored.user, started.user) ? stored : null
}

async function refreshSession(started: AuthSession): Promise<AuthSession | null> {
  // While this tab waited for the lock, another may already have rotated the token.
  const before = followStoredSession(started)
  if (before !== undefined) return before
  try {
    const response = await fetch(config.tokenUrl, {
      method: 'POST',
      headers: { 'Content-Type': 'application/x-www-form-urlencoded' },
      body: new URLSearchParams({
        grant_type: 'refresh_token',
        refresh_token: started.refreshToken,
        client_id: config.clientId,
      }),
    })

    // A logout or account switch during the refresh wins over the stale result.
    if (currentSession !== started) return refreshedByAnotherTab(started)

    if (!response.ok) {
      // The token may have been rejected only because another tab (without Web Locks)
      // rotated it first; its session is still valid.
      const after = followStoredSession(started)
      if (after !== undefined) return after
      // Refresh failed — user needs to re-login
      logout()
      return null
    }

    const tokenData = (await response.json()) as {
      access_token: string
      refresh_token: string
      expires_in: number
    }

    const user = await fetchUserInfo(tokenData.access_token)
    if (currentSession !== started) return refreshedByAnotherTab(started)
    // A refresh must never silently swap the signed-in account.
    if (!sameAccount(started.user, user)) {
      logout()
      return null
    }

    const session: AuthSession = {
      user,
      accessToken: tokenData.access_token,
      refreshToken: tokenData.refresh_token,
      expiresAt: Date.now() + tokenData.expires_in * 1000,
    }

    currentSession = session
    saveSession(session)
    notifyAuthChanged()
    return session
  } catch (err) {
    // Network or userinfo failure: keep the session (it may still work) but report it.
    console.warn('Token refresh failed:', err instanceof Error ? err.message : String(err))
    return null
  }
}

/**
 * Ensure we have a valid access token.
 * Refreshes if expired. Returns null if unable to authenticate.
 */
export async function ensureValidToken(): Promise<string | null> {
  if (!currentSession) return null
  if (currentSession.expiresAt > Date.now() + 60_000) {
    return currentSession.accessToken
  }
  const refreshed = await refreshToken()
  return refreshed?.accessToken ?? null
}

/** Log out: clear session and notify listeners. */
export function logout(): void {
  currentSession = null
  refreshInFlight = null
  saveSession(null)
  notifyAuthChanged()
}

// ── Email OTP (built-in) auth ──

/** Request a login OTP code via email. Returns a token for use with attemptOtp. */
export async function requestLoginEmail(email: string): Promise<string> {
  const response = await fetch(`${config.apiBaseUrl}/request-login-email`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ email }),
  })
  if (!response.ok) {
    const body = await response.text()
    throw new Error(`Failed to request login email: ${response.status} ${body}`)
  }
  const data = (await response.json()) as { token: string }
  return data.token
}

/** Verify OTP code and create session. Returns session info. */
export async function attemptOtp(email: string, code: string, token: string): Promise<AuthSession> {
  const response = await fetch(`${config.apiBaseUrl}/attempt-otp`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ email, code, token }),
  })
  if (!response.ok) {
    const body = await response.text()
    throw new Error(`OTP verification failed: ${response.status} ${body}`)
  }
  const data = (await response.json()) as { sessionId: string }

  // Fetch user info using the session
  const userResponse = await fetch(`${config.apiBaseUrl}/get-current-user`, {
    headers: { Cookie: `sessionId=${data.sessionId}` },
    credentials: 'include',
  })

  let user: AuthUser = { id: '', displayName: email.split('@')[0] ?? 'User', email, avatarUrl: null }
  if (userResponse.ok) {
    const userData = (await userResponse.json()) as {
      id?: string
      username?: string
      email?: string
      profilePicture?: string
    }
    user = {
      id: userData.id ?? '',
      displayName: userData.username ?? email.split('@')[0] ?? 'User',
      email: userData.email ?? email,
      avatarUrl: userData.profilePicture ?? null,
    }
  }

  const session: AuthSession = {
    user,
    accessToken: data.sessionId,
    refreshToken: '',
    expiresAt: Date.now() + 365 * 24 * 60 * 60 * 1000, // 1 year
  }

  currentSession = session
  saveSession(session)
  refreshInFlight = null
  notifyAuthChanged()
  return session
}

/** Request a registration OTP code via email. Returns a token. */
export async function requestRegistrationEmail(email: string): Promise<string> {
  const response = await fetch(`${config.apiBaseUrl}/request-registration-email`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ email, captcha: '' }),
  })
  if (!response.ok) {
    const body = await response.text()
    throw new Error(`Failed to request registration email: ${response.status} ${body}`)
  }
  const data = (await response.json()) as { token: string }
  return data.token
}

/** Verify registration OTP and create account. Returns session info. */
export async function submitRegistrationOtp(
  email: string,
  code: string,
  username: string,
  token: string,
): Promise<AuthSession> {
  const response = await fetch(`${config.apiBaseUrl}/submit-registration-otp`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ email, code, username, token, agreed: true }),
  })
  if (!response.ok) {
    const body = await response.text()
    throw new Error(`Registration failed: ${response.status} ${body}`)
  }
  const data = (await response.json()) as { sessionId: string }

  const user: AuthUser = {
    id: '',
    displayName: username,
    email,
    avatarUrl: null,
  }

  const session: AuthSession = {
    user,
    accessToken: data.sessionId,
    refreshToken: '',
    expiresAt: Date.now() + 30 * 24 * 60 * 60 * 1000, // 30 days
  }

  currentSession = session
  saveSession(session)
  refreshInFlight = null
  notifyAuthChanged()
  return session
}

/** Fetch user info from the Lyku userinfo endpoint. */
async function fetchUserInfo(accessToken: string): Promise<AuthUser> {
  const response = await fetch(config.userinfoUrl, {
    headers: { Authorization: `Bearer ${accessToken}` },
  })

  if (!response.ok) {
    throw new Error(`Failed to fetch user info: ${response.status}`)
  }

  const data = (await response.json()) as {
    id?: string
    sub?: string
    name?: string
    display_name?: string
    email?: string
    avatar_url?: string
    picture?: string
  }

  return {
    id: data.id ?? data.sub ?? '',
    displayName: data.display_name ?? data.name ?? 'Unknown',
    email: data.email ?? '',
    avatarUrl: data.avatar_url ?? data.picture ?? null,
  }
}
