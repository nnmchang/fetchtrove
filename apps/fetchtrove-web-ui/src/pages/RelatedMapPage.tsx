// 作品同士をタグの一致度(Jaccard係数)で結んだ「関連マップ」。
//
// レイアウトはd3-forceの力学シミュレーションで一度だけ(マウント時/dir
// 変更時)計算し、以後は静的な座標として保持する。tickごとにReact state
// を更新すると数百ノードで毎フレーム再レンダリングが走り重くなるため、
// シミュレーションを`stop()`した状態で手動tickを規定回数回して収束させて
// から、最終座標だけをstateに反映する方式にしている。
import { forceCenter, forceCollide, forceLink, forceManyBody, forceSimulation, type SimulationNodeDatum } from 'd3-force'
import { useEffect, useRef, useState } from 'react'
import { useNavigate } from 'react-router-dom'
import * as api from '../api'
import { useLibraryState } from '../libraryManager'

interface LayoutNode extends SimulationNodeDatum {
  id: string
  title: string
  author: string | null
  thumbnailUrl: string | null
}

interface ResolvedEdge {
  x1: number
  y1: number
  x2: number
  y2: number
  weight: number
}

const NODE_RADIUS = 28
const WIDTH = 1600
const HEIGHT = 1000
const SIMULATION_TICKS = 300
const MIN_SCALE = 0.2
const MAX_SCALE = 3

export default function RelatedMapPage() {
  const { dir } = useLibraryState()
  const navigate = useNavigate()
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState<string | null>(null)
  const [nodes, setNodes] = useState<LayoutNode[]>([])
  const [edges, setEdges] = useState<ResolvedEdge[]>([])
  const [transform, setTransform] = useState({ x: 0, y: 0, scale: 1 })
  const [isDragging, setIsDragging] = useState(false)
  const dragOrigin = useRef<{ pointerId: number; startX: number; startY: number; x: number; y: number } | null>(null)
  const svgRef = useRef<SVGSVGElement>(null)

  useEffect(() => {
    setLoading(true)
    setError(null)

    api
      .getRelatedGraph(dir)
      .then((result) => {
        const layoutNodes: LayoutNode[] = result.nodes.map((n) => ({
          id: n.path,
          title: n.title,
          author: n.author,
          thumbnailUrl: n.thumbnailUrl,
        }))
        interface LinkDatum {
          source: string | LayoutNode
          target: string | LayoutNode
          weight: number
        }
        const linkObjs: LinkDatum[] = result.edges.map((e) => ({ source: e.source, target: e.target, weight: e.weight }))

        const simulation = forceSimulation(layoutNodes)
          .force(
            'link',
            forceLink<LayoutNode, LinkDatum>(linkObjs)
              .id((d) => d.id)
              .distance((d) => 260 - d.weight * 180)
              .strength((d) => d.weight),
          )
          .force('charge', forceManyBody().strength(-260))
          .force('center', forceCenter(WIDTH / 2, HEIGHT / 2))
          .force('collide', forceCollide(NODE_RADIUS + 12))
          .stop()
        for (let i = 0; i < SIMULATION_TICKS; i++) simulation.tick()

        setNodes(layoutNodes)
        setEdges(
          linkObjs.map((l) => {
            const s = l.source as LayoutNode
            const t = l.target as LayoutNode
            return { x1: s.x ?? 0, y1: s.y ?? 0, x2: t.x ?? 0, y2: t.y ?? 0, weight: l.weight }
          }),
        )
      })
      .catch((err: unknown) => {
        setError(err instanceof Error ? err.message : String(err))
      })
      .finally(() => setLoading(false))
  }, [dir])

  // (screenX, screenY)を画面上に固定したままscaleだけ変える。中心を
  // 固定しない単純な`scale`更新だと、ノードがWIDTH/HEIGHT中心付近にしか
  // 無いため、拡大するほど原点(0,0)基準で外側へ弾き飛ばされて画面外に
  // 消えてしまう。
  const zoomAtScreenPoint = (factor: number, screenX: number, screenY: number) => {
    setTransform((t) => {
      const newScale = Math.min(MAX_SCALE, Math.max(MIN_SCALE, t.scale * factor))
      const logicalX = (screenX - t.x) / t.scale
      const logicalY = (screenY - t.y) / t.scale
      return { x: screenX - logicalX * newScale, y: screenY - logicalY * newScale, scale: newScale }
    })
  }

  const zoomAtCenter = (factor: number) => {
    const rect = svgRef.current?.getBoundingClientRect()
    zoomAtScreenPoint(factor, (rect?.width ?? WIDTH) / 2, (rect?.height ?? HEIGHT) / 2)
  }

  const onWheel = (e: React.WheelEvent<SVGSVGElement>) => {
    e.preventDefault()
    const rect = e.currentTarget.getBoundingClientRect()
    zoomAtScreenPoint(e.deltaY > 0 ? 0.9 : 1.1, e.clientX - rect.left, e.clientY - rect.top)
  }

  const onBackgroundPointerDown = (e: React.PointerEvent<SVGSVGElement>) => {
    e.currentTarget.setPointerCapture(e.pointerId)
    dragOrigin.current = { pointerId: e.pointerId, startX: e.clientX, startY: e.clientY, x: transform.x, y: transform.y }
    setIsDragging(true)
  }

  const onBackgroundPointerMove = (e: React.PointerEvent<SVGSVGElement>) => {
    const origin = dragOrigin.current
    if (!origin || origin.pointerId !== e.pointerId) return
    setTransform((t) => ({
      ...t,
      x: origin.x + (e.clientX - origin.startX),
      y: origin.y + (e.clientY - origin.startY),
    }))
  }

  const onBackgroundPointerUp = (e: React.PointerEvent<SVGSVGElement>) => {
    if (dragOrigin.current?.pointerId === e.pointerId) {
      dragOrigin.current = null
      setIsDragging(false)
    }
  }

  const openViewer = (path: string) => navigate(`/viewer?path=${encodeURIComponent(path)}`)

  return (
    <div style={{ height: '100%', display: 'flex', flexDirection: 'column', background: 'var(--bg-primary, #0f0f13)' }}>
      <div
        style={{
          padding: '12px 16px',
          display: 'flex',
          alignItems: 'center',
          justifyContent: 'space-between',
          borderBottom: '1px solid var(--border-color, #2a2a31)',
        }}
      >
        <div>
          <h1 style={{ margin: 0, fontSize: 16, color: 'var(--text-primary, #e5e5ea)' }}>関連マップ</h1>
          <p style={{ margin: '2px 0 0', fontSize: 12, color: 'var(--text-tertiary, #8b8b93)' }}>
            タグの一致度が高い作品同士を線でつないでいます。ノードをクリックすると開きます。
          </p>
        </div>
        <div style={{ display: 'flex', gap: 6 }}>
          <button onClick={() => zoomAtCenter(1.2)} style={zoomButtonStyle}>
            +
          </button>
          <button onClick={() => zoomAtCenter(1 / 1.2)} style={zoomButtonStyle}>
            −
          </button>
        </div>
      </div>

      <div style={{ flex: 1, minHeight: 0, position: 'relative', overflow: 'hidden' }}>
        {loading && <CenterMessage>読み込み中...</CenterMessage>}
        {!loading && error && <CenterMessage>取得に失敗しました: {error}</CenterMessage>}
        {!loading && !error && nodes.length === 0 && (
          <CenterMessage>関連付けられる作品がありません(タグが一致する組み合わせがまだ無いようです)。</CenterMessage>
        )}
        {!loading && !error && nodes.length > 0 && (
          <svg
            ref={svgRef}
            width="100%"
            height="100%"
            onWheel={onWheel}
            onPointerDown={onBackgroundPointerDown}
            onPointerMove={onBackgroundPointerMove}
            onPointerUp={onBackgroundPointerUp}
            onPointerLeave={onBackgroundPointerUp}
            style={{ cursor: isDragging ? 'grabbing' : 'grab', touchAction: 'none' }}
          >
            <defs>
              <clipPath id="related-map-node-clip">
                <circle cx={0} cy={0} r={NODE_RADIUS} />
              </clipPath>
            </defs>
            <g transform={`translate(${transform.x}, ${transform.y}) scale(${transform.scale})`}>
              {edges.map((edge, i) => (
                <line
                  key={i}
                  x1={edge.x1}
                  y1={edge.y1}
                  x2={edge.x2}
                  y2={edge.y2}
                  stroke="#8b5cf6"
                  strokeOpacity={0.15 + edge.weight * 0.6}
                  strokeWidth={1 + edge.weight * 4}
                />
              ))}
              {nodes.map((node) => (
                <g
                  key={node.id}
                  transform={`translate(${node.x ?? 0}, ${node.y ?? 0})`}
                  onPointerDown={(e) => e.stopPropagation()}
                  onClick={() => openViewer(node.id)}
                  style={{ cursor: 'pointer' }}
                >
                  <circle r={NODE_RADIUS} fill="#2a2a31" stroke="#8b5cf6" strokeWidth={1.5} />
                  {node.thumbnailUrl && (
                    <image
                      href={node.thumbnailUrl}
                      x={-NODE_RADIUS}
                      y={-NODE_RADIUS}
                      width={NODE_RADIUS * 2}
                      height={NODE_RADIUS * 2}
                      preserveAspectRatio="xMidYMid slice"
                      clipPath="url(#related-map-node-clip)"
                    />
                  )}
                  <text
                    y={NODE_RADIUS + 14}
                    textAnchor="middle"
                    fontSize={11}
                    fill="#e5e5ea"
                    style={{ pointerEvents: 'none' }}
                  >
                    {truncateTitle(node.title)}
                  </text>
                </g>
              ))}
            </g>
          </svg>
        )}
      </div>
    </div>
  )
}

function truncateTitle(title: string): string {
  return title.length > 12 ? `${title.slice(0, 12)}…` : title
}

function CenterMessage({ children }: { children: React.ReactNode }) {
  return (
    <div
      style={{
        position: 'absolute',
        inset: 0,
        display: 'flex',
        alignItems: 'center',
        justifyContent: 'center',
        color: 'var(--text-tertiary, #8b8b93)',
        fontSize: 13,
        padding: 24,
        textAlign: 'center',
      }}
    >
      {children}
    </div>
  )
}

const zoomButtonStyle: React.CSSProperties = {
  width: 28,
  height: 28,
  borderRadius: 6,
  border: '1px solid #3a3a42',
  background: '#1a1a1f',
  color: '#e5e5ea',
  fontSize: 16,
  cursor: 'pointer',
}
