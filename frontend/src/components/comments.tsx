import { useState, type ReactNode } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Loader2, MessageSquare, Network, Search, Star, Users } from 'lucide-react'
import { toast } from 'sonner'

import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { Label } from '@/components/ui/label'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { Separator } from '@/components/ui/separator'
import { api } from '@/lib/api'
import { formatTime } from '@/lib/format'
import { MAX_COMMENT, RATING_LABEL } from '@/lib/ratings'
import { toastError } from '@/lib/mutations'
import { cn } from '@/lib/utils'

const RATING_CLASS: Record<number, string> = {
  1: 'border-destructive/40 bg-destructive/10 text-destructive',
  2: 'border-warning/40 bg-warning/10 text-warning-foreground',
  3: 'border-border',
  4: 'border-success/40 bg-success/10 text-success',
  5: 'border-success/40 bg-success/15 text-success',
}

export function RatingBadge({ rating, className }: { rating: number; className?: string }) {
  if (!rating) return null
  return (
    <Badge variant="outline" className={cn('gap-1 font-normal', RATING_CLASS[Math.round(rating)], className)}>
      <Star className="size-3" /> {RATING_LABEL[Math.round(rating)]}
    </Badge>
  )
}

export interface CommentTarget {
  hash: string
  name: string
  size: number
}

/**
 * Comments and ratings of one file: other people's (from sources and Kad),
 * and ours when `editable` (files we have: downloading, shared, history).
 */
export function CommentsDialog({
  file,
  editable,
  extra,
  onClose,
}: {
  file: CommentTarget | null
  editable: boolean
  /** Extra information shown on top (search result metadata). */
  extra?: ReactNode
  onClose: () => void
}) {
  const queryClient = useQueryClient()
  const hash = file?.hash ?? ''
  const comments = useQuery({
    queryKey: ['comments', hash],
    queryFn: () => api.comments(hash),
    enabled: !!file,
    // While Kad looks, refresh now and then.
    refetchInterval: (q) => (q.state.data?.searching ? 2000 : false),
  })
  const searchKad = useMutation({
    mutationFn: () => api.searchComments(hash, file?.size ?? 0),
    onSuccess: () => void queryClient.invalidateQueries({ queryKey: ['comments', hash] }),
    onError: toastError,
  })

  const c = comments.data

  return (
    <Dialog open={!!file} onOpenChange={(o) => !o && onClose()}>
      <DialogContent className="max-h-[90vh] overflow-y-auto sm:max-w-xl">
        <DialogHeader>
          <DialogTitle className="pr-6 break-all">{file?.name}</DialogTitle>
          <DialogDescription className="font-mono text-xs">{file?.hash}</DialogDescription>
        </DialogHeader>

        {extra}

        {editable && file ? (
          <NoteEditor
            key={`${hash}:${c?.mine?.rating ?? 0}:${c?.mine?.comment ?? ''}`}
            hash={hash}
            initialRating={c?.mine?.rating ?? 0}
            initialText={c?.mine?.comment ?? ''}
          />
        ) : null}

        <div className="space-y-3">
          <div className="flex flex-wrap items-center gap-2">
            <h3 className="text-sm font-medium">Comentarios de otros</h3>
            {c?.average ? <RatingBadge rating={c.average} /> : null}
            <Button
              size="sm"
              variant="outline"
              className="ml-auto"
              onClick={() => searchKad.mutate()}
              disabled={searchKad.isPending || c?.searching || !file?.size}
            >
              {c?.searching ? <Loader2 className="animate-spin" /> : <Search />}
              {c?.searching ? 'Buscando en Kad…' : 'Buscar en Kad'}
            </Button>
          </div>
          {!c || c.others.length === 0 ? (
            <p className="text-muted-foreground text-sm">
              {c?.searching
                ? 'Preguntando a los nodos de Kad…'
                : 'Nadie ha comentado este fichero todavía. También llegan solos de las fuentes cuando lo descargas.'}
            </p>
          ) : (
            <ul className="space-y-2">
              {c.others.map((n, i) => (
                <li key={i} className="rounded-md border p-3 text-sm">
                  <div className="flex flex-wrap items-center gap-2">
                    <RatingBadge rating={n.rating} />
                    <span className="text-muted-foreground flex items-center gap-1 text-xs">
                      {n.origin === 'kad' ? <Network className="size-3" /> : <Users className="size-3" />}
                      {n.origin === 'kad' ? 'Kad' : n.from}
                    </span>
                    <span className="text-muted-foreground ml-auto text-xs">{formatTime(n.at)}</span>
                  </div>
                  {n.comment ? <p className="mt-1.5 break-words">{n.comment}</p> : null}
                  {n.name && n.name !== file?.name ? (
                    <p className="text-muted-foreground mt-1 truncate text-xs" title={n.name}>
                      Lo tiene como: {n.name}
                    </p>
                  ) : null}
                </li>
              ))}
            </ul>
          )}
        </div>

        <DialogFooter>
          <Button variant="outline" onClick={onClose}>
            Cerrar
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

/** Our rating and comment; starts from what is saved (keyed by it). */
function NoteEditor({ hash, initialRating, initialText }: { hash: string; initialRating: number; initialText: string }) {
  const queryClient = useQueryClient()
  const [rating, setRating] = useState(initialRating)
  const [text, setText] = useState(initialText)
  const save = useMutation({
    mutationFn: () => api.setComment(hash, rating, text),
    onSuccess: (c) => {
      queryClient.setQueryData(['comments', hash], c)
      toast.success(
        c.mine ? 'Valoración guardada: se enviará a quien lo baje de ti y se publicará en Kad' : 'Valoración quitada',
      )
    },
    onError: toastError,
  })
  const dirty = initialRating !== rating || initialText !== text.trim()
  return (
          <div className="space-y-3">
            <h3 className="text-sm font-medium">Tu valoración</h3>
            <div className="grid gap-3 sm:grid-cols-[12rem_1fr]">
              <div className="space-y-1.5">
                <Label htmlFor="rating">Puntuación</Label>
                <Select value={String(rating)} onValueChange={(v) => setRating(Number(v))}>
                  <SelectTrigger id="rating" className="w-full">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    {[0, 5, 4, 3, 2, 1].map((r) => (
                      <SelectItem key={r} value={String(r)}>
                        {RATING_LABEL[r]}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              </div>
              <div className="space-y-1.5">
                <Label htmlFor="comment">Comentario</Label>
                <input
                  id="comment"
                  value={text}
                  maxLength={MAX_COMMENT}
                  onChange={(e) => setText(e.target.value)}
                  placeholder="Por ejemplo: es un fake, no es lo que dice"
                  className="border-input focus-visible:ring-ring/50 focus-visible:border-ring h-9 w-full rounded-md border bg-transparent px-3 text-sm shadow-xs outline-none focus-visible:ring-[3px]"
                />
                <div className="text-muted-foreground text-right text-xs tabular">
                  {text.length}/{MAX_COMMENT}
                </div>
              </div>
            </div>
            <p className="text-muted-foreground text-xs">
              Como en eMule: se envía a quien se baja el fichero de ti, se publica en Kad si lo compartes y la
              puntuación se anuncia al servidor.
            </p>
            <div className="flex justify-end">
              <Button size="sm" onClick={() => save.mutate()} disabled={!dirty || save.isPending}>
                {save.isPending ? <Loader2 className="animate-spin" /> : null}
                Guardar valoración
              </Button>
            </div>
            <Separator />
          </div>
  )
}

/** Row button that opens the comments of a file, with how many there are. */
export function CommentButton({
  count,
  myRating,
  onClick,
}: {
  count: number
  myRating: number
  onClick: () => void
}) {
  const label =
    count > 0 ? `${count} ${count === 1 ? 'comentario' : 'comentarios'} · valorar` : 'Comentarios y valoración'
  return (
    <Button
      size="icon-sm"
      variant="ghost"
      onClick={onClick}
      aria-label={label}
      title={label}
      className={cn('relative', (count > 0 || myRating > 0) && 'text-primary')}
    >
      <MessageSquare />
      {count > 0 ? (
        <span className="bg-primary text-primary-foreground absolute -top-0.5 -right-0.5 min-w-3.5 rounded-full px-0.5 text-[9px] leading-3.5">
          {count > 9 ? '9+' : count}
        </span>
      ) : null}
    </Button>
  )
}
