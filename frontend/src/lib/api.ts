// Types mirror crates/rustmule-core/src/model.rs (camelCase JSON).

import { UNAUTHORIZED_EVENT, password } from '@/lib/auth'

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
      obfuscated: boolean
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
  /** Bytes per second, all downloads together. */
  downloadSpeed: number
  /** Bytes per second, all uploads together. */
  uploadSpeed: number
  /** rustmule version. */
  version: string
  kad: KadStatus
}

export type KadState = 'disabled' | 'noNodes' | 'connecting' | 'connected'

export interface KadStatus {
  state: KadState
  contacts: number
  responsive: number
  lookups: number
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
  obfuscationPort: number | null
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
  /** Also ask the other servers in the list over UDP (default true). */
  global?: boolean
  /** Also search the Kad network (default true). */
  kad?: boolean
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
  album: string | null
  title: string | null
  /** Users' rating from the server, 1 (fake) to 5 (excellent). */
  rating: number | null
  format: string | null
  /** Comments and ratings known from other people. */
  comments: number
  link: string
  known: boolean
  /** In the history: downloaded before. */
  downloaded?: boolean
}

export interface SearchInfo {
  id: number
  text: string
  state: 'running' | 'finished'
  moreAvailable: boolean
  results: SearchEntry[]
  globalServers: number
  globalSkipped: number
  globalRunning: boolean
  kadRunning: boolean
  kadResults: number
}

export type DownloadState = 'queued' | 'downloading' | 'paused' | 'complete' | 'error'

export interface DownloadInfo {
  hash: string
  name: string
  size: number
  state: DownloadState
  transferred: number
  speed: number
  sources: number
  queuedSources: number
  activeSources: number
  /** One char per part: 0 missing, 1 partial, 2 downloaded, 3 verified. */
  parts: string
  /** How much of each part has arrived, 0–100 (same order as `parts`). */
  partFill?: number[]
  fileName: string | null
  error: string | null
  addedAt: number
  link: string
  myRating: number
  comments: number
}

export interface HistoryEntry {
  hash: string
  name: string
  size: number
  addedAt: number
  completedAt: number
  link: string
  myRating: number
  comments: number
}

export interface FileNote {
  rating: number
  comment: string
}

export interface RemoteNote {
  origin: 'peer' | 'kad'
  from: string
  name: string
  rating: number
  comment: string
  at: number
}

export interface FileComments {
  hash: string
  mine: FileNote | null
  others: RemoteNote[]
  average: number | null
  searching: boolean
}

export interface BanInfo {
  ip: string
  until: number
  reason: string
}

export type UpnpStatus =
  | { state: 'off' }
  | { state: 'searching' }
  | { state: 'open'; externalIp: string | null; tcpPort: number; udpPort: number | null; router: string }
  | { state: 'failed'; error: string }

export interface SecurityStatus {
  obfuscation: 'required' | 'preferred'
  tunnel: { interface: string; up: boolean } | null
  tcpPort: number
  forwardedPort: number | null
  /** Ports opened on the router with UPnP. */
  upnp: UpnpStatus
  rotateUserHash: boolean
  shareFiles: boolean
  ipfilterRanges: number
  bans: BanInfo[]
  counters: {
    rejectedNotPublic: number
    rejectedFiltered: number
    rejectedBanned: number
    rejectedPlain: number
    rejectedLimit: number
    handshakeFailures: number
    protocolViolations: number
    corruptParts: number
    skippedPlainSources: number
  }
  incomingDir: string
}

export interface SharedFileInfo {
  hash: string
  name: string
  path: string
  size: number
  link: string
  /** Bytes uploaded from this file since rustmule started. */
  uploaded: number
  /** Upload requests for this file since rustmule started. */
  requests: number
  myRating: number
  comments: number
}

export type UploadState = 'connecting' | 'uploading'

export interface UploadInfo {
  id: number
  peer: string
  fileName: string
  fileHash: string
  state: UploadState
  sent: number
  speed: number
  seconds: number
}

export interface QueuedUpload {
  rank: number
  peer: string
  fileName: string
  fileHash: string
  waiting: number
  reachable: boolean
}

export interface UploadsView {
  sharing: boolean
  slots: number
  limitKbps: number
  totalUploaded: number
  active: UploadInfo[]
  queue: QueuedUpload[]
}

export type ObfuscationMode = 'required' | 'preferred'

export interface Settings {
  nickname: string
  autoConnect: boolean
  tcpPort: number
  obfuscation: ObfuscationMode
  rotateUserHash: boolean
  shareFiles: boolean
  uploadLimitKbps: number
  uploadSlots: number
  sharedDirs: string[]
  incomingDir: string
  maxPeerConnections: number
  maxSessionsPerFile: number
  auditLog: boolean
  auditVerbose: boolean
  kadEnabled: boolean
  upnp: boolean
}

export type LogLevel = 'error' | 'warn' | 'info' | 'debug' | 'trace'

export interface LogEntry {
  id: number
  /** Unix time in ms. */
  ts: number
  level: LogLevel
  target: string
  message: string
}

export interface LogPage {
  enabled: boolean
  verbose: boolean
  entries: LogEntry[]
}

export type SettingKey = keyof Settings

export interface FolderEntry {
  name: string
  path: string
}

export interface FolderList {
  /** null: the starting places (disks, mounted folders). */
  path: string | null
  /** null at the top: back to the starting places. */
  parent: string | null
  folders: FolderEntry[]
  truncated: boolean
}

export interface SettingsView {
  values: Settings
  locked: SettingKey[]
  restartRequired: SettingKey[]
  fixed: {
    dataDir: string
    incomingDir: string
    tempDir: string
    requireInterface: string | null
    portFromVpn: boolean
  }
  limits: {
    nickMaxChars: number
    portMin: number
    maxConnections: [number, number]
    sessionsPerFile: [number, number]
    maxSharedDirs: number
    uploadLimit: [number, number]
    uploadSlots: [number, number]
  }
}

export type EngineEvent =
  | ({ type: 'status' } & Status)
  | { type: 'serversChanged' }
  | ({ type: 'serverMessage' } & ServerMessage)
  | { type: 'searchUpdated'; id: number; resultCount: number; state: SearchInfo['state'] }
  | { type: 'downloadsChanged' }
  | { type: 'sharedChanged' }
  | { type: 'securityChanged' }
  | { type: 'settingsChanged' }
  | { type: 'kadChanged' }
  | { type: 'uploadsChanged' }
  | { type: 'historyChanged' }
  | { type: 'commentsChanged'; hash: string }
  | { type: 'log'; level: 'info' | 'warn' | 'error'; message: string }
  | { type: 'resync' }
  | { type: 'logLine'; data: LogEntry }
  | { type: 'logResync' }

/** Bridge the Android app exposes to its WebView (absent in a browser). */
interface AndroidBridge {
  apiUrl(): string
  token(): string
  /** Where finished downloads are on the phone, in words. */
  downloadsDir?(): string
  /** The app's own settings (connection, downloads folder). */
  openAppSettings?(): void
  /** Paints the phone's status and gesture bars ("#rrggbb"). */
  setSystemBarsColor?(hex: string): void
  /** Opens a finished download, by its name in the folder, with another app. */
  openFile?(name: string): void
}
declare global {
  interface Window {
    rustmuleAndroid?: AndroidBridge
  }
}
const android = typeof window !== 'undefined' ? window.rustmuleAndroid : undefined
/** The app's bridge, when this page runs inside the Android app (local mode). */
export const androidApp = android
/** The Android app showing a computer's rustmule (remote mode): it can only
 *  save files through the system's download manager. */
export const inAppRemote =
  !android && typeof navigator !== 'undefined' && navigator.userAgent.includes('rustmule-app')

const BASE = (android?.apiUrl() ?? (import.meta.env.VITE_API_URL as string | undefined))?.replace(/\/$/, '') ?? ''
/** Per-start secret of the Android app, or the password typed in this
 *  browser; empty when the API needs none (Docker, desktop). */
const token = () => android?.token() ?? password()
const withToken = (url: string) => {
  const t = token()
  return t ? `${url}${url.includes('?') ? '&' : '?'}token=${encodeURIComponent(t)}` : url
}

export class ApiError extends Error {
  readonly status: number
  constructor(status: number, message: string) {
    super(message)
    this.status = status
  }
}

async function request<T>(method: string, path: string, body?: unknown): Promise<T> {
  const t = token()
  const init: RequestInit = { method, headers: t ? { Authorization: `Bearer ${encodeURIComponent(t)}` } : {} }
  if (body instanceof Blob || body instanceof ArrayBuffer) {
    init.body = body
    ;(init.headers as Record<string, string>)['Content-Type'] = 'application/octet-stream'
  } else if (body !== undefined) {
    init.body = JSON.stringify(body)
    ;(init.headers as Record<string, string>)['Content-Type'] = 'application/json'
  }
  const res = await fetch(`${BASE}/api${path}`, init)
  if (res.status === 401) window.dispatchEvent(new CustomEvent(UNAUTHORIZED_EVENT))
  if (!res.ok) {
    let message = `${res.status} ${res.statusText}`
    try {
      const data = (await res.json()) as { error?: string }
      if (data.error) message = data.error.replace(/^invalid input: /, '')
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
  importServerMetUrl: (url: string) => request<{ added: number }>('POST', '/servers/import/url', { url }),

  client: () => request<{ openHere: boolean; openWithHelper?: boolean; linkHandler?: boolean }>('GET', '/client'),
  fileTicket: (hash: string, action: 'open' | 'reveal') =>
    request<{ url: string }>('POST', `/files/${hash}/ticket`, { action }),
  folderTicket: () => request<{ url: string }>('POST', '/folder/ticket'),
  setLinkHandler: (enabled: boolean) => request<void>('POST', '/link-handler', { enabled }),
  openFile: (hash: string) => request<void>('POST', `/files/${hash}/open`),
  revealFile: (hash: string) => request<void>('POST', `/files/${hash}/reveal`),
  openFolder: () => request<void>('POST', '/folder/open'),

  kad: () => request<KadStatus>('GET', '/kad'),
  importNodesDat: (file: Blob) => request<{ added: number }>('POST', '/kad/nodes', file),
  importNodesDatUrl: (url: string) => request<{ added: number }>('POST', '/kad/nodes/url', { url }),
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
  clearCompleted: () => request<{ removed: number }>('POST', '/downloads/clear-completed'),

  history: () => request<HistoryEntry[]>('GET', '/history'),
  removeHistory: (hashes: string[]) => request<{ removed: number }>('POST', '/history/remove', { hashes }),
  clearHistory: () => request<{ removed: number }>('DELETE', '/history'),

  comments: (hash: string) => request<FileComments>('GET', `/comments/${enc(hash)}`),
  setComment: (hash: string, rating: number, comment: string) =>
    request<FileComments>('PUT', `/comments/${enc(hash)}`, { rating, comment }),
  searchComments: (hash: string, size: number) => request<void>('POST', `/comments/${enc(hash)}/search`, { size }),
  pauseDownload: (hash: string) => request<void>('POST', `/downloads/${hash}/pause`),
  resumeDownload: (hash: string) => request<void>('POST', `/downloads/${hash}/resume`),

  shared: () => request<SharedFileInfo[]>('GET', '/shared'),
  rescanShared: () => request<void>('POST', '/shared/rescan'),
  deleteShared: (hash: string) => request<void>('DELETE', `/shared/${enc(hash)}`),
  uploads: () => request<UploadsView>('GET', '/uploads'),

  security: () => request<SecurityStatus>('GET', '/security'),
  settings: () => request<SettingsView>('GET', '/settings'),
  /** Folders of the computer where rustmule runs; without a path, where to start. */
  folders: (path?: string) =>
    request<FolderList>('GET', path ? `/folders?path=${encodeURIComponent(path)}` : '/folders'),
  updateSettings: (changes: Partial<Settings>) => request<SettingsView>('PUT', '/settings', changes),
  unban: (ip: string) => request<void>('DELETE', `/security/bans/${enc(ip)}`),

  logs: (after = 0) => request<LogPage>('GET', `/logs?after=${after}`),
  logsDownloadUrl: () => withToken(`${BASE}/api/logs/download`),
}

/** A finished file, to show in the browser (or download, if `download`). */
export function fileUrl(hash: string, download = false): string {
  return withToken(`${BASE}/api/files/${hash}${download ? '?download=1' : ''}`)
}

/** Whether the API takes this password (or needs none): true, false, or
 *  null when the server cannot be reached. */
export async function checkPassword(candidate: string): Promise<boolean | null> {
  const t = android?.token() ?? candidate
  try {
    const res = await fetch(`${BASE}/api/health`, {
      headers: t ? { Authorization: `Bearer ${encodeURIComponent(t)}` } : {},
    })
    if (res.status === 401) return false
    return res.ok ? true : null
  } catch {
    return null
  }
}

export function wsUrl(): string {
  if (BASE) return withToken(`${BASE.replace(/^http/, 'ws')}/api/ws`)
  const proto = window.location.protocol === 'https:' ? 'wss:' : 'ws:'
  return withToken(`${proto}//${window.location.host}/api/ws`)
}
