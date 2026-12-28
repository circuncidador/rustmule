import { useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { toast } from 'sonner'

import { androidApp, api, fileUrl, inAppRemote } from '@/lib/api'
import { toastError } from '@/lib/mutations'

/** Extensions that run something when opened: confirm first, since a fake
 *  "video.exe" is the oldest trick on eMule. */
const PROGRAM_EXTENSIONS = new Set([
  'exe', 'msi', 'msp', 'bat', 'cmd', 'com', 'scr', 'pif', 'cpl', 'msc', 'ps1', 'psm1', 'vbs', 'vbe', 'js',
  'jse', 'wsf', 'wsh', 'hta', 'lnk', 'reg', 'inf', 'jar', 'apk', 'xapk', 'sh', 'app', 'dmg', 'pkg', 'deb',
  'rpm', 'appimage',
])

export function isProgram(name: string): boolean {
  const dot = name.lastIndexOf('.')
  return dot >= 0 && PROGRAM_EXTENSIONS.has(name.slice(dot + 1).toLowerCase())
}

export interface FileToOpen {
  hash: string
  name: string
}

/** How to open a finished file from wherever this page runs:
 *  - Android app on the phone: with the phone's app for that type.
 *  - The computer running rustmule (desktop): with its default program.
 *  - Android app as a remote, or any other browser: download it there. */
export function useFileOpener() {
  const client = useQuery({ queryKey: ['client'], queryFn: api.client, staleTime: Infinity })
  const openHere = client.data?.openHere ?? false
  const [confirming, setConfirming] = useState<FileToOpen | null>(null)

  const launch = (f: FileToOpen) => {
    if (androidApp?.openFile) {
      androidApp.openFile(f.name)
    } else if (openHere) {
      api.openFile(f.hash).catch(toastError)
    } else if (inAppRemote) {
      // A WebView hands an attachment to the download manager.
      window.location.href = fileUrl(f.hash, true)
    } else {
      window.open(fileUrl(f.hash), '_blank', 'noopener')
      toast.info(`Abriendo «${f.name}» en este dispositivo`)
    }
  }

  return {
    /** Where the file opens, for labels. */
    target: androidApp || openHere ? ('here' as const) : ('download' as const),
    /** The computer can show it in its folder. */
    canReveal: openHere,
    canOpenFolder: openHere,
    open: (f: FileToOpen) => (isProgram(f.name) ? setConfirming(f) : launch(f)),
    reveal: (f: FileToOpen) => api.revealFile(f.hash).catch(toastError),
    openFolder: () => api.openFolder().catch(toastError),
    confirming,
    confirm: () => {
      if (confirming) launch(confirming)
      setConfirming(null)
    },
    cancel: () => setConfirming(null),
  }
}

export type FileOpener = ReturnType<typeof useFileOpener>

/** Double click on a row, but not on its buttons, checkbox or menu. */
export function onRowDoubleClick(open: () => void) {
  return (e: React.MouseEvent) => {
    if ((e.target as HTMLElement).closest('button, a, input, [role="menuitem"], [role="checkbox"]')) return
    window.getSelection()?.removeAllRanges()
    open()
  }
}
