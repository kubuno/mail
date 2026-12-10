import { useQuery } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'
import { FlaskConical } from 'lucide-react'
import { api } from '@kubuno/sdk'

/**
 * Demo mode, as reported by the mail server (`GET /mail/settings`). The server
 * is the source of truth: the core hands it `KUBUNO_DEMO_MODE` when the whole
 * instance is a public demo. In demo mode no real mailbox can be connected and
 * mail only travels inside the demo.
 */
export function useMailDemo(): boolean {
  const { data } = useQuery({
    queryKey: ['mail-module-info'],
    queryFn: () => api.get<{ demo?: boolean }>('/mail/settings').then(r => r.data),
    staleTime: Infinity,
  })
  return data?.demo === true
}

/** Short explanation shown where an external connection would normally be offered. */
export function DemoNotice({ children }: { children?: React.ReactNode }) {
  const { t } = useTranslation('mail')
  return (
    <div className="flex items-start gap-2 rounded-lg border border-primary/30 bg-primary/5 px-3 py-2 text-sm text-text-secondary">
      <FlaskConical size={16} className="mt-0.5 flex-shrink-0 text-primary" />
      <div>
        <p className="font-medium text-text-primary">
          {t('mail_demo_title', { defaultValue: 'Demo mailbox' })}
        </p>
        <p className="text-xs leading-relaxed">
          {children ?? t('mail_demo_body', {
            defaultValue: 'This mailbox is fictional. Connecting a real account or sending to real addresses is disabled in the demo; messages only travel inside the demo.',
          })}
        </p>
      </div>
    </div>
  )
}
