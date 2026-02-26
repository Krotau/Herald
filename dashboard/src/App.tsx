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

const ROUTES_ENDPOINT = "/internals/dashboard/routes"

export default function App() {
  const [routes, setRoutes] = useState<RouteInfo[]>([])
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState<string | null>(null)

  async function fetchRoutes() {
    setLoading(true)
    try {
      const resp = await fetch(ROUTES_ENDPOINT)
      if (!resp.ok) throw new Error(`HTTP ${resp.status}`)
      const data: RouteInfo[] = await resp.json()
      setRoutes(data)
      setError(null)
    } catch (e) {
      setError(`Failed to fetch routes: ${String(e)}`)
    } finally {
      setLoading(false)
    }
  }

  useEffect(() => {
    fetchRoutes()
    const timer = window.setInterval(fetchRoutes, 5000)
    return () => window.clearInterval(timer)
  }, [])

  const sortedRoutes = useMemo(() => [...routes].sort((a, b) => a.prefix.localeCompare(b.prefix)), [routes])

  return (
    <main className="page">
      <div className="container">
        <Card className="p-5">
          <div className="header-row">
            <div>
              <p className="eyebrow">Herald</p>
              <h1 className="title">Dashboard</h1>
              <p className="subtitle">Live route table (static + Scout)</p>
            </div>
            <Button onClick={fetchRoutes} variant="outline">
              <RefreshCw size={16} style={{ marginRight: 8 }} />
              Refresh
            </Button>
          </div>
        </Card>

        {loading && <Card className="p-5 muted">Loading routes…</Card>}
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
          {!loading && sortedRoutes.length === 0 && <div className="empty">No routes discovered yet.</div>}
        </Card>

        <div className="mobile-list mobile-only">
          {!loading && sortedRoutes.length === 0 && <Card className="p-5 muted">No routes discovered yet.</Card>}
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
