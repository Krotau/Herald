import { useEffect, useMemo, useState } from "react"
import { RefreshCw } from "lucide-react"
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

const ROUTES_ENDPOINT = "/internals/dashboard/routes"
const EVENTS_ENDPOINT = "/internals/dashboard/events"

export default function App() {
  const [routes, setRoutes] = useState<RouteInfo[]>([])
  const [stats, setStats] = useState<DashboardPayload["stats"]>({
    active_requests: 0,
    total_requests: 0,
    requests_last_60s: 0,
    dynamic_routes_count: 0,
    active_by_upstream: {},
  })
  const [initialLoading, setInitialLoading] = useState(true)
  const [refreshing, setRefreshing] = useState(false)
  const [error, setError] = useState<string | null>(null)

  async function fetchRoutes(showSpinner = false) {
    if (showSpinner) setRefreshing(true)
    try {
      const resp = await fetch(ROUTES_ENDPOINT)
      if (!resp.ok) throw new Error(`HTTP ${resp.status}`)
      const data: DashboardPayload = await resp.json()
      setRoutes(data.routes ?? [])
      setStats(
        data.stats ?? {
          active_requests: 0,
          total_requests: 0,
          requests_last_60s: 0,
          dynamic_routes_count: 0,
          active_by_upstream: {},
        },
      )
      setError(null)
    } catch (e) {
      setError(`Failed to fetch routes: ${String(e)}`)
    } finally {
      setInitialLoading(false)
      if (showSpinner) setRefreshing(false)
    }
  }

  useEffect(() => {
    fetchRoutes(false)
  }, [])

  useEffect(() => {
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
  }, [])

  const sortedRoutes = useMemo(() => [...routes].sort((a, b) => a.prefix.localeCompare(b.prefix)), [routes])
  const upstreamActivity = useMemo(
    () => Object.entries(stats.active_by_upstream ?? {}).sort((a, b) => b[1] - a[1]),
    [stats.active_by_upstream],
  )

  return (
    <main className="page">
      <div className="container">
        <Card className="p-5">
          <div className="header-row">
            <div>
              <p className="eyebrow">Herald</p>
              <h1 className="title">Dashboard</h1>
              <p className="subtitle">Dynamic routes discovered by Scout</p>
            </div>
            <Button onClick={() => fetchRoutes(true)} variant="outline" disabled={refreshing}>
              <RefreshCw size={16} style={{ marginRight: 8 }} />
              {refreshing ? "Refreshing..." : "Refresh"}
            </Button>
          </div>
        </Card>

        <div className="stats-grid">
          <Card className="p-4"><div className="label">Dynamic routes</div><div className="stat">{stats.dynamic_routes_count}</div></Card>
          <Card className="p-4"><div className="label">Active requests</div><div className="stat">{stats.active_requests}</div></Card>
          <Card className="p-4"><div className="label">Requests last 60s</div><div className="stat">{stats.requests_last_60s}</div></Card>
          <Card className="p-4"><div className="label">Total requests</div><div className="stat">{stats.total_requests}</div></Card>
        </div>

        <Card className="p-4">
          <div className="label">Active connections by upstream</div>
          {upstreamActivity.length === 0 ? (
            <div className="muted" style={{ marginTop: 8 }}>No active upstream connections.</div>
          ) : (
            <div className="upstream-grid">
              {upstreamActivity.map(([upstream, active]) => (
                <div key={upstream} className="upstream-item">
                  <span className="mono">{upstream}</span>
                  <strong>{active}</strong>
                </div>
              ))}
            </div>
          )}
        </Card>

        {initialLoading && <Card className="p-5 muted">Loading routes…</Card>}
        {error && <Card className="p-5 error">{error}</Card>}

        <Card className="table-wrap desktop-only">
          <table className="routes-table">
            <thead>
              <tr>
                <th>Prefix</th>
                <th>Subdomain</th>
                <th>Upstream</th>
                <th>Strip Prefix</th>
              </tr>
            </thead>
            <tbody>
              {sortedRoutes.map((r) => (
                <tr key={`${r.prefix}-${r.upstream_host}-${r.upstream_port}`}>
                  <td className="mono">{r.prefix}</td>
                  <td>{r.subdomain || "-"}</td>
                  <td className="mono">{r.upstream_host}:{r.upstream_port}</td>
                  <td className="mono">{r.strip_prefix || "-"}</td>
                </tr>
              ))}
            </tbody>
          </table>
          {!initialLoading && sortedRoutes.length === 0 && <div className="empty">No routes discovered yet.</div>}
        </Card>

        <div className="mobile-list mobile-only">
          {!initialLoading && sortedRoutes.length === 0 && <Card className="p-5 muted">No routes discovered yet.</Card>}
          {sortedRoutes.map((r) => (
            <Card key={`${r.prefix}-${r.upstream_host}-${r.upstream_port}`} className="mobile-route-card">
              <div className="mobile-card-title mono">{r.prefix}</div>
              <div className="mobile-grid">
                <div>
                  <span className="label">Subdomain</span>
                  <div className="value">{r.subdomain || "-"}</div>
                </div>
                <div>
                  <span className="label">Strip Prefix</span>
                  <div className="value mono">{r.strip_prefix || "-"}</div>
                </div>
                <div className="full-width">
                  <span className="label">Upstream</span>
                  <div className="value mono">{r.upstream_host}:{r.upstream_port}</div>
                </div>
              </div>
            </Card>
          ))}
        </div>
      </div>
    </main>
  )
}
