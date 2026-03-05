import { useEffect, useMemo, useState } from "react"
import type { FormEvent } from "react"
import { KeyRound, RefreshCw, ShieldCheck, Users2 } from "lucide-react"
import { Button } from "./components/ui/button"
import { Card } from "./components/ui/card"
import "./index.css"

type RouteInfo = {
  prefix: string
  subdomain?: string | null
  upstream_host: string
  upstream_port: number
  strip_prefix?: string | null
}

type DashboardPayload = {
  routes: RouteInfo[]
  stats: {
    active_requests: number
    total_requests: number
    requests_last_60s: number
    dynamic_routes_count: number
    active_by_upstream: Record<string, number>
  }
}

type UpstreamEvent = {
  upstream: string
  active_for_upstream: number
  active_requests: number
  total_requests: number
  requests_last_60s: number
}

type UserRecord = {
  id: number
  username: string
  created_at: number
}

type ApiKeyRecord = {
  id: number
  user_id: number
  username: string
  key_prefix: string
  masked_key: string
  created_at: number
  last_used_at?: number | null
}

type GeneratedApiKey = {
  user_id: number
  username: string
  key: string
  key_prefix: string
  created_at: number
}

type TabKey = "requests" | "api-keys" | "users"

const ROUTES_ENDPOINT = "/internals/dashboard/routes"
const EVENTS_ENDPOINT = "/internals/dashboard/events"
const LOGIN_ENDPOINT = "/internals/dashboard/api/login"
const USERS_ENDPOINT = "/internals/dashboard/api/users"
const API_KEYS_ENDPOINT = "/internals/dashboard/api/api-keys"
const GENERATE_API_KEY_ENDPOINT = "/internals/dashboard/api/api-keys/generate"

const EMPTY_STATS: DashboardPayload["stats"] = {
  active_requests: 0,
  total_requests: 0,
  requests_last_60s: 0,
  dynamic_routes_count: 0,
  active_by_upstream: {},
}

const TABS: { key: TabKey; label: string; icon: typeof ShieldCheck }[] = [
  { key: "requests", label: "Current Requests", icon: ShieldCheck },
  { key: "api-keys", label: "API Keys", icon: KeyRound },
  { key: "users", label: "Users", icon: Users2 },
]

async function fetchJson<T>(url: string, init?: RequestInit): Promise<T> {
  const response = await fetch(url, {
    ...init,
    headers: {
      "Content-Type": "application/json",
      ...(init?.headers ?? {}),
    },
  })

  if (!response.ok) {
    let detail = `HTTP ${response.status}`
    try {
      const data = (await response.json()) as { error?: string }
      if (data.error) detail = data.error
    } catch {
      // keep default detail
    }
    throw new Error(detail)
  }

  return (await response.json()) as T
}

export default function App() {
  const [tab, setTab] = useState<TabKey>("requests")
  const [authenticated, setAuthenticated] = useState(false)
  const [authLoading, setAuthLoading] = useState(true)
  const [loginUsername, setLoginUsername] = useState("admin")
  const [loginPassword, setLoginPassword] = useState("")
  const [loginError, setLoginError] = useState<string | null>(null)
  const [loginBusy, setLoginBusy] = useState(false)

  const [routes, setRoutes] = useState<RouteInfo[]>([])
  const [stats, setStats] = useState<DashboardPayload["stats"]>(EMPTY_STATS)
  const [users, setUsers] = useState<UserRecord[]>([])
  const [apiKeys, setApiKeys] = useState<ApiKeyRecord[]>([])
  const [generatedKey, setGeneratedKey] = useState<GeneratedApiKey | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [refreshing, setRefreshing] = useState(false)

  const [newUserName, setNewUserName] = useState("")
  const [userBusy, setUserBusy] = useState(false)

  const [showGenerateModal, setShowGenerateModal] = useState(false)
  const [generateBusy, setGenerateBusy] = useState(false)
  const [userSearch, setUserSearch] = useState("")
  const [selectedUserId, setSelectedUserId] = useState<number | null>(null)

  const sortedRoutes = useMemo(() => [...routes].sort((a, b) => a.prefix.localeCompare(b.prefix)), [routes])
  const upstreamActivity = useMemo(
    () => Object.entries(stats.active_by_upstream ?? {}).sort((a, b) => b[1] - a[1]),
    [stats.active_by_upstream],
  )

  const usersWithoutKeys = useMemo(() => {
    const taken = new Set(apiKeys.map((record) => record.user_id))
    return users.filter((user) => !taken.has(user.id))
  }, [users, apiKeys])

  const filteredUsers = useMemo(() => {
    const needle = userSearch.trim().toLowerCase()
    return usersWithoutKeys.filter((user) => user.username.toLowerCase().includes(needle))
  }, [usersWithoutKeys, userSearch])

  async function loadRoutes(showSpinner = false) {
    if (showSpinner) setRefreshing(true)
    try {
      const data = await fetchJson<DashboardPayload>(ROUTES_ENDPOINT)
      setRoutes(data.routes ?? [])
      setStats(data.stats ?? EMPTY_STATS)
      setError(null)
      return true
    } catch (err) {
      const message = String(err)
      if (message.includes("dashboard login required") || message.includes("HTTP 401")) {
        setAuthenticated(false)
        setLoginError(null)
      } else {
        setError(`Failed to fetch dashboard stats: ${message}`)
      }
      return false
    } finally {
      setAuthLoading(false)
      if (showSpinner) setRefreshing(false)
    }
  }

  async function loadUsers() {
    try {
      const data = await fetchJson<{ users: UserRecord[] }>(USERS_ENDPOINT)
      setUsers(data.users ?? [])
    } catch (err) {
      setError(`Failed to load users: ${String(err)}`)
    }
  }

  async function loadApiKeys() {
    try {
      const data = await fetchJson<{ api_keys: ApiKeyRecord[] }>(API_KEYS_ENDPOINT)
      setApiKeys(data.api_keys ?? [])
    } catch (err) {
      setError(`Failed to load API keys: ${String(err)}`)
    }
  }

  async function refreshAll(showSpinner = false) {
    const ok = await loadRoutes(showSpinner)
    if (!ok) return
    await Promise.all([loadUsers(), loadApiKeys()])
  }

  useEffect(() => {
    refreshAll(false)
  }, [])

  useEffect(() => {
    if (!authenticated) return

    const es = new EventSource(EVENTS_ENDPOINT)
    es.addEventListener("upstream", (event) => {
      try {
        const payload = JSON.parse((event as MessageEvent).data) as UpstreamEvent
        setStats((prev) => {
          const nextByUpstream = { ...(prev.active_by_upstream ?? {}) }
          if (payload.active_for_upstream > 0) {
            nextByUpstream[payload.upstream] = payload.active_for_upstream
          } else {
            delete nextByUpstream[payload.upstream]
          }
          return {
            ...prev,
            active_requests: payload.active_requests,
            total_requests: payload.total_requests,
            requests_last_60s: payload.requests_last_60s,
            active_by_upstream: nextByUpstream,
          }
        })
      } catch {
        // ignore malformed event payload
      }
    })

    return () => {
      es.close()
    }
  }, [authenticated])

  async function handleLogin(event: FormEvent) {
    event.preventDefault()
    setLoginBusy(true)
    setLoginError(null)

    try {
      await fetchJson<{ ok: boolean; username: string }>(LOGIN_ENDPOINT, {
        method: "POST",
        body: JSON.stringify({ username: loginUsername, password: loginPassword }),
      })
      setAuthenticated(true)
      setLoginPassword("")
      await refreshAll(false)
    } catch (err) {
      setAuthenticated(false)
      setLoginError(String(err))
    } finally {
      setAuthLoading(false)
      setLoginBusy(false)
    }
  }

  async function handleCreateUser(event: FormEvent) {
    event.preventDefault()
    setUserBusy(true)
    setError(null)

    try {
      await fetchJson<UserRecord>(USERS_ENDPOINT, {
        method: "POST",
        body: JSON.stringify({ username: newUserName }),
      })
      setNewUserName("")
      await loadUsers()
    } catch (err) {
      setError(`Failed to create user: ${String(err)}`)
    } finally {
      setUserBusy(false)
    }
  }

  async function handleGenerateKey() {
    if (!selectedUserId) return
    setGenerateBusy(true)
    setError(null)

    try {
      const data = await fetchJson<{ generated: GeneratedApiKey }>(GENERATE_API_KEY_ENDPOINT, {
        method: "POST",
        body: JSON.stringify({ user_id: selectedUserId }),
      })
      setGeneratedKey(data.generated)
      setShowGenerateModal(false)
      setUserSearch("")
      setSelectedUserId(null)
      await loadApiKeys()
      await loadUsers()
      setTab("api-keys")
    } catch (err) {
      setError(`Failed to generate API key: ${String(err)}`)
    } finally {
      setGenerateBusy(false)
    }
  }

  function openGenerateModal() {
    setGeneratedKey(null)
    setUserSearch("")
    setSelectedUserId(filteredUsers[0]?.id ?? null)
    setShowGenerateModal(true)
  }

  useEffect(() => {
    if (!showGenerateModal) return
    if (!filteredUsers.length) {
      setSelectedUserId(null)
      return
    }
    if (!filteredUsers.some((user) => user.id === selectedUserId)) {
      setSelectedUserId(filteredUsers[0].id)
    }
  }, [filteredUsers, selectedUserId, showGenerateModal])

  if (authLoading) {
    return (
      <main className="shell shell-loading">
        <Card className="panel loading-card">Checking dashboard session…</Card>
      </main>
    )
  }

  if (!authenticated) {
    return (
      <main className="shell">
        <section className="auth-stage">
          <Card className="auth-panel">
            <p className="eyebrow">Herald Control</p>
            <h1 className="title">Dashboard Sign-In</h1>
            <p className="subtitle">Use the configured dashboard admin credentials to manage users and keys.</p>
            <form className="auth-form" onSubmit={handleLogin}>
              <label>
                <span className="field-label">Username</span>
                <input value={loginUsername} onChange={(e) => setLoginUsername(e.target.value)} autoComplete="username" />
              </label>
              <label>
                <span className="field-label">Password</span>
                <input
                  type="password"
                  value={loginPassword}
                  onChange={(e) => setLoginPassword(e.target.value)}
                  autoComplete="current-password"
                />
              </label>
              {loginError && <div className="error-box">{loginError}</div>}
              <Button type="submit" disabled={loginBusy}>{loginBusy ? "Signing in…" : "Sign In"}</Button>
            </form>
          </Card>
        </section>
      </main>
    )
  }

  return (
    <main className="shell">
      <div className="canvas" />
      <section className="workspace">
        <Card className="hero-card">
          <div>
            <p className="eyebrow">Herald</p>
            <h1 className="title">Control Center</h1>
            <p className="subtitle">Inspect live traffic, issue one opaque API key per user, and keep gateway access tight.</p>
          </div>
          <Button onClick={() => refreshAll(true)} variant="outline" disabled={refreshing}>
            <RefreshCw size={16} style={{ marginRight: 8 }} />
            {refreshing ? "Refreshing…" : "Refresh"}
          </Button>
        </Card>

        <div className="tab-strip" role="tablist" aria-label="Dashboard sections">
          {TABS.map(({ key, label, icon: Icon }) => (
            <button
              key={key}
              type="button"
              className={`tab-button ${tab === key ? "tab-active" : ""}`}
              onClick={() => setTab(key)}
            >
              <Icon size={15} />
              <span>{label}</span>
            </button>
          ))}
        </div>

        {generatedKey && (
          <Card className="alert-card success-card">
            <div className="alert-header">API key generated for {generatedKey.username}</div>
            <div className="key-reveal mono">{generatedKey.key}</div>
            <div className="muted">This is shown once. Keep it secure.</div>
          </Card>
        )}

        {error && <Card className="alert-card error-card">{error}</Card>}

        {tab === "requests" && (
          <section className="tab-panel">
            <div className="stats-grid">
              <Card className="metric-card"><span className="metric-label">Dynamic routes</span><strong>{stats.dynamic_routes_count}</strong></Card>
              <Card className="metric-card"><span className="metric-label">Active requests</span><strong>{stats.active_requests}</strong></Card>
              <Card className="metric-card"><span className="metric-label">Requests last 60s</span><strong>{stats.requests_last_60s}</strong></Card>
              <Card className="metric-card"><span className="metric-label">Total requests</span><strong>{stats.total_requests}</strong></Card>
            </div>

            <div className="split-grid">
              <Card className="panel">
                <div className="panel-title">Active Upstreams</div>
                {upstreamActivity.length === 0 ? (
                  <div className="muted">No active upstream connections.</div>
                ) : (
                  <div className="stack-list">
                    {upstreamActivity.map(([upstream, active]) => (
                      <div key={upstream} className="stack-row">
                        <span className="mono">{upstream}</span>
                        <strong>{active}</strong>
                      </div>
                    ))}
                  </div>
                )}
              </Card>

              <Card className="panel">
                <div className="panel-title">Discovered Routes</div>
                {sortedRoutes.length === 0 ? (
                  <div className="muted">No routes discovered yet.</div>
                ) : (
                  <div className="route-list">
                    {sortedRoutes.map((route) => (
                      <div className="route-item" key={`${route.prefix}-${route.upstream_host}-${route.upstream_port}`}>
                        <div>
                          <div className="mono route-prefix">{route.prefix}</div>
                          <div className="muted small-text">{route.subdomain || "no subdomain"}</div>
                        </div>
                        <div className="route-meta mono">{route.upstream_host}:{route.upstream_port}</div>
                      </div>
                    ))}
                  </div>
                )}
              </Card>
            </div>
          </section>
        )}

        {tab === "api-keys" && (
          <section className="tab-panel">
            <Card className="panel panel-tight">
              <div className="panel-toolbar">
                <div>
                  <div className="panel-title">Opaque API Keys</div>
                  <div className="muted">Each user is limited to a single active key.</div>
                </div>
                <Button onClick={openGenerateModal} disabled={!usersWithoutKeys.length}>
                  Generate Key
                </Button>
              </div>
              {!apiKeys.length ? (
                <div className="muted empty-block">No API keys have been issued yet.</div>
              ) : (
                <div className="table-shell">
                  <table className="data-table">
                    <thead>
                      <tr>
                        <th>User</th>
                        <th>Prefix</th>
                        <th>Masked Key</th>
                        <th>Created</th>
                        <th>Last Used</th>
                      </tr>
                    </thead>
                    <tbody>
                      {apiKeys.map((record) => (
                        <tr key={record.id}>
                          <td>{record.username}</td>
                          <td className="mono">{record.key_prefix}</td>
                          <td className="mono">{record.masked_key}</td>
                          <td>{formatTimestamp(record.created_at)}</td>
                          <td>{record.last_used_at ? formatTimestamp(record.last_used_at) : "Never"}</td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              )}
            </Card>
          </section>
        )}

        {tab === "users" && (
          <section className="tab-panel split-grid users-grid">
            <Card className="panel">
              <div className="panel-title">Create User</div>
              <form className="stack-form" onSubmit={handleCreateUser}>
                <label>
                  <span className="field-label">Username</span>
                  <input
                    value={newUserName}
                    onChange={(e) => setNewUserName(e.target.value)}
                    placeholder="service-account"
                  />
                </label>
                <Button type="submit" disabled={userBusy || !newUserName.trim()}>
                  {userBusy ? "Creating…" : "Add User"}
                </Button>
              </form>
            </Card>

            <Card className="panel">
              <div className="panel-title">Registered Users</div>
              {!users.length ? (
                <div className="muted">No users yet.</div>
              ) : (
                <div className="stack-list">
                  {users.map((user) => (
                    <div className="stack-row" key={user.id}>
                      <div>
                        <div>{user.username}</div>
                        <div className="muted small-text">Created {formatTimestamp(user.created_at)}</div>
                      </div>
                      <span className={`pill ${apiKeys.some((record) => record.user_id === user.id) ? "pill-on" : "pill-off"}`}>
                        {apiKeys.some((record) => record.user_id === user.id) ? "Key Issued" : "No Key"}
                      </span>
                    </div>
                  ))}
                </div>
              )}
            </Card>
          </section>
        )}
      </section>

      {showGenerateModal && (
        <div className="modal-backdrop" onClick={() => setShowGenerateModal(false)}>
          <Card className="modal-card" onClick={(event) => event.stopPropagation()}>
            <div className="panel-title">Generate API Key</div>
            <div className="muted">Select a user without an existing key.</div>
            <label>
              <span className="field-label">Search users</span>
              <input value={userSearch} onChange={(e) => setUserSearch(e.target.value)} placeholder="Filter users" />
            </label>
            <div className="user-picker">
              {filteredUsers.length === 0 ? (
                <div className="muted">No eligible users found.</div>
              ) : (
                filteredUsers.map((user) => (
                  <button
                    type="button"
                    key={user.id}
                    className={`picker-item ${selectedUserId === user.id ? "picker-selected" : ""}`}
                    onClick={() => setSelectedUserId(user.id)}
                  >
                    <span>{user.username}</span>
                    <span className="muted small-text">#{user.id}</span>
                  </button>
                ))
              )}
            </div>
            <div className="modal-actions">
              <Button variant="outline" onClick={() => setShowGenerateModal(false)}>Cancel</Button>
              <Button onClick={handleGenerateKey} disabled={!selectedUserId || generateBusy || !filteredUsers.length}>
                {generateBusy ? "Generating…" : "Generate"}
              </Button>
            </div>
          </Card>
        </div>
      )}
    </main>
  )
}

function formatTimestamp(timestamp: number) {
  return new Date(timestamp * 1000).toLocaleString()
}
