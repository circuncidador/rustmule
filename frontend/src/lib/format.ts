const UNITS = ['B', 'KB', 'MB', 'GB', 'TB']

export function formatBytes(bytes: number, digits = 1): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return '0 B'
  const i = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), UNITS.length - 1)
  const value = bytes / 1024 ** i
  return `${value.toFixed(i === 0 ? 0 : digits)} ${UNITS[i]}`
}

export function formatSpeed(bytesPerSec: number): string {
  return bytesPerSec > 0 ? `${formatBytes(bytesPerSec)}/s` : '—'
}

export function formatNumber(n: number | null | undefined): string {
  return n == null ? '—' : n.toLocaleString('es-ES')
}

export function formatDuration(secs: number | null | undefined): string {
  if (!secs) return ''
  const h = Math.floor(secs / 3600)
  const m = Math.floor((secs % 3600) / 60)
  const s = secs % 60
  const pad = (v: number) => v.toString().padStart(2, '0')
  return h > 0 ? `${h}:${pad(m)}:${pad(s)}` : `${m}:${pad(s)}`
}

export function formatTime(unixSecs: number): string {
  return new Date(unixSecs * 1000).toLocaleTimeString('es-ES', {
    hour: '2-digit',
    minute: '2-digit',
  })
}

export function fileTypeLabel(type: string | null | undefined): string {
  switch (type) {
    case 'Audio':
      return 'Audio'
    case 'Video':
      return 'Vídeo'
    case 'Image':
      return 'Imagen'
    case 'Pro':
      return 'Programa'
    case 'Doc':
      return 'Documento'
    case 'Arc':
      return 'Archivo'
    case 'Iso':
      return 'Imagen CD'
    default:
      return type ?? '—'
  }
}
