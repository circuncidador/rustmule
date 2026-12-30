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
 *  - The computer where rustmule is installed as a service: through
 *    rustmule-abrir.exe, with a one-use ticket (a service cannot open
 *    anything on the desktop itself).
 *  - Android app as a remote, or any other browser: download it there. */
export function useFileOpener() {
  const client = useQuery({ queryKey: ['client'], queryFn: api.client, staleTime: Infinity })
  const openHere = client.data?.openHere ?? false
  const helper = client.data?.openWithHelper ?? false
  /** Windows hands rustmule-abrir:<ticket> to rustmule-abrir.exe. A link
   *  click launches it without touching this page (setting location.href
   *  can leave the page half navigated if the address is not handled). */
  const viaHelper = (ticket: Promise<{ url: string }>) =>
    ticket.then(({ url }) => {
      const a = document.createElement('a')
      a.href = url
      a.rel = 'noopener'
      document.body.append(a)
      a.click()
      a.remove()
    }, toastError)
  const [confirming, setConfirming] = useState<FileToOpen | null>(null)

  const launch = (f: FileToOpen) => {
    if (androidApp?.openFile) {
      androidApp.openFile(f.name)
    } else if (openHere) {
      api.openFile(f.hash).catch(toastError)
    } else if (helper) {
      void viaHelper(api.fileTicket(f.hash, 'open'))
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
    target: androidApp || openHere || helper ? ('here' as const) : ('download' as const),
    /** The computer can show it in its folder. */
    canReveal: openHere || helper,
    canOpenFolder: openHere || helper,
    open: (f: FileToOpen) => (isProgram(f.name) ? setConfirming(f) : launch(f)),
    reveal: (f: FileToOpen) =>
      helper ? viaHelper(api.fileTicket(f.hash, 'reveal')) : api.revealFile(f.hash).catch(toastError),
    openFolder: () => (helper ? viaHelper(api.folderTicket()) : api.openFolder().catch(toastError)),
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
