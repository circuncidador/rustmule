// Types mirror crates/rustmule-core/src/model.rs (camelCase JSON).

export type ConnectionStatus =
  | { state: 'disconnected' }
  | { state: 'connecting'; serverId: string }
  | {
      state: 'connected'
      serverId: string
      serverName: string | null
      clientId: number
      lowId: boolean
      users: number
      files: number
    }

export interface HashingProgress {
  file: string
  done: number
  total: number
}

export interface Status {
  nickname: string
  userHash: string
  connection: ConnectionStatus
  sharedFiles: number
  downloads: number
  hashing: HashingProgress | null
  tcpPort: number
}

export interface ServerInfo {
  id: string
  host: string
  port: number
  name: string | null
  description: string | null
  users: number | null
  files: number | null
  failures: number
}

export interface ServerMessage {
  at: number
  text: string
}

export type FileType = 'audio' | 'video' | 'image' | 'program' | 'document' | 'archive' | 'cd_image'

export interface SearchRequest {
  text: string
  fileType?: FileType | null
  minSize?: number | null
  maxSize?: number | null
  extension?: string | null
}

export interface SearchEntry {
  hash: string
  name: string
  size: number
  fileType: string | null
  sources: number
  completeSources: number
  artist: string | null
  lengthSecs: number | null
  bitrate: number | null
  codec: string | null
  link: string
  known: boolean
}

export interface SearchInfo {
  id: number
  text: string
  state: 'running' | 'finished'
  moreAvailable: boolean
  results: SearchEntry[]
}

export type DownloadState = 'queued' | 'paused' | 'complete'

export interface DownloadInfo {
  hash: string
  name: string
  size: number
  state: DownloadState
  transferred: number
  speed: number
  sources: number
  addedAt: number
  link: string
}

export interface SharedFileInfo {
  hash: string
  name: string
  path: string
  size: number
  link: string
}

export type EngineEvent =
  | ({ type: 'status' } & Status)
  | { type: 'serversChanged' }
  | ({ type: 'serverMessage' } & ServerMessage)
  | { type: 'searchUpdated'; id: number; resultCount: number; state: SearchInfo['state'] }
  | { type: 'downloadsChanged' }
  | { type: 'sharedChanged' }
  | { type: 'log'; level: 'info' | 'warn' | 'error'; message: string }
  | { type: 'resync' }

const BASE = (import.meta.env.VITE_API_URL as string | undefined)?.replace(/\/$/, '') ?? ''

export class ApiError extends Error {
  readonly status: number
  constructor(status: number, message: string) {
    super(message)
    this.status = status
  }
}

async function request<T>(method: string, path: string, body?: unknown): Promise<T> {
  const init: RequestInit = { method, headers: {} }
  if (body instanceof Blob || body instanceof ArrayBuffer) {
    init.body = body
    ;(init.headers as Record<string, string>)['Content-Type'] = 'application/octet-stream'
  } else if (body !== undefined) {
    init.body = JSON.stringify(body)
    ;(init.headers as Record<string, string>)['Content-Type'] = 'application/json'
  }
  const res = await fetch(`${BASE}/api${path}`, init)
  if (!res.ok) {
    let message = `${res.status} ${res.statusText}`
    try {
      const data = (await res.json()) as { error?: string }
      if (data.error) message = data.error
    } catch {
      // Body was not JSON; keep the status text.
    }
    throw new ApiError(res.status, message)
  }
  if (res.status === 204 || res.status === 202) return undefined as T
  const text = await res.text()
  return (text ? JSON.parse(text) : undefined) as T
}

const enc = encodeURIComponent

export const api = {
  status: () => request<Status>('GET', '/status'),

  servers: () => request<ServerInfo[]>('GET', '/servers'),
  addServer: (host: string, port: number, name?: string) =>
    request<ServerInfo>('POST', '/servers', { host, port, name: name || null }),
  removeServer: (id: string) => request<void>('DELETE', `/servers/${enc(id)}`),
  importServerMet: (file: Blob) => request<{ added: number }>('POST', '/servers/import', file),
  connect: (id?: string) => request<void>('POST', id ? `/servers/${enc(id)}/connect` : '/connect'),
  disconnect: () => request<void>('POST', '/disconnect'),
  serverMessages: () => request<ServerMessage[]>('GET', '/server-messages'),

  search: (req: SearchRequest) => request<{ id: number }>('POST', '/searches', req),
  getSearch: (id: number) => request<SearchInfo>('GET', `/searches/${id}`),
  searchMore: (id: number) => request<void>('POST', `/searches/${id}/more`),

  downloads: () => request<DownloadInfo[]>('GET', '/downloads'),
  addDownloadLink: (link: string) => request<DownloadInfo>('POST', '/downloads', { link }),
  addDownload: (e: Pick<SearchEntry, 'hash' | 'name' | 'size'>) =>
    request<DownloadInfo>('POST', '/downloads', { hash: e.hash, name: e.name, size: e.size }),
  removeDownload: (hash: string) => request<void>('DELETE', `/downloads/${hash}`),
  pauseDownload: (hash: string) => request<void>('POST', `/downloads/${hash}/pause`),
  resumeDownload: (hash: string) => request<void>('POST', `/downloads/${hash}/resume`),

  shared: () => request<SharedFileInfo[]>('GET', '/shared'),
  rescanShared: () => request<void>('POST', '/shared/rescan'),
}

export function wsUrl(): string {
  if (BASE) return `${BASE.replace(/^http/, 'ws')}/api/ws`
  const proto = window.location.protocol === 'https:' ? 'wss:' : 'ws:'
  return `${proto}//${window.location.host}/api/ws`
}
