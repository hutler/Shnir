export type Access = { actor_id: string; project_id: string; role: string; scopes: string[]; csrf: string };
export type Project = { project_id: string; name: string; archived: boolean };
export type Issue = {
  issue_id: string; title: string; kind: string; severity: string; count: number;
  first_seen: string; last_seen: string; status: string; owner?: string; revision: number; fix_build_id?: string;
};
export type EventSummary = { event_id: string; occurred_at: string; build_id?: string; environment: string };
type TrackerQa = {
  task_key: string; revision: number; cycle_id: string; result: 'awaiting_qa'|'passed'|'failed';
  profile: string; build_id: string; sha256: string; platform: string;
  ci: { run_id: string; attempt_id: string };
  checks: Record<string,string>; required: string[];
};
export type Detail = Issue & {
  potask?: (TrackerQa & { recheck: boolean; previous: TrackerQa[] }) | null;
  events: EventSummary[];
  history: { status: string; actor_id: string; at: string; owner?: string }[];
};
export type Diagnostic = EventSummary & {
  state: string; reason?: string; message?: string; channel?: string; session_id?: string;
  source?: string; grouping?: {version: number; basis: string}; issue_id?: string;
  tags?: Record<string, string>; kind: string;
  build?: {
    ci?: { instance:string; project:string; run_id:string; attempt_id:string };
    package?: { name:string; size:number; sha256:string };
    run_url?:string; channel?:string; release:string; platform:string;
    sources: { kind:string; root:string; commit?:string; instance?:string; depot?:string; branch?:string; revision?:number; shelf_id?:number; shelf_version?:number }[];
    modules: { name:string; debug_id:string; image?:string; pdb?:string }[];
  };
  trace?: { status:string; version:number; reason:string; recommendation:string; stack_complete?:boolean;
    modules: {module:string; debug_id?:string; base?:string}[] };
  exception?: { type: string; message?: string; module?: string;
    frames?: { module?: string; file?: string; line?: number; function?: string; rva?: string | number; quality?:string; project?:boolean }[] };
  breadcrumbs?: { at: string; category: string; action: string }[];
  attachments?: { file_id: string; kind: string; size: number; state: string }[];
};

export const statuses = ['New', 'Open', 'Investigating', 'Resolved', 'Regressed', 'Ignored', 'Archived'];
export const api = '/api/v1';
export function pathPart(value: string) {
  if (!/^[\w.-]{1,128}$/.test(value) || value === '.' || value === '..') throw Error('Invalid identifier');
  return value;
}
export function time(value: string) {
  const ms = Date.parse(value);
  return Number.isNaN(ms) ? '—' : new Date(ms).toISOString().replace('T', ' ').slice(0, 19);
}
export function message(e: unknown) {
  return e instanceof Error ? e.message : 'Unexpected response';
}
export class Session {
  constructor(private expired: () => void, private csrf = '') {}
  async request<T>(path: string, method = 'GET', body?: object, revision?: number): Promise<T> {
    const headers: Record<string, string> = { Accept: 'application/json' };
    if (method !== 'GET' && this.csrf) headers['X-CSRF-Token'] = this.csrf;
    if (revision !== undefined) headers['If-Match'] = String(revision);
    if (body) headers['Content-Type'] = 'application/json';
    const response = await fetch(api + path, { method, headers, body: JSON.stringify(body),
      redirect: 'error', credentials: 'same-origin', cache: 'no-store', signal: AbortSignal.timeout(15000)
    }).catch(() => { throw Error('Server unreachable. Check the connection and try again.'); });
    if (response.status === 401 && (path !== '/session' || method === 'DELETE')) this.expired();
    if (response.status === 204) return undefined as T;
    const result = await response.json().catch(() => null);
    if (!response.ok) {
      if (response.status === 401) throw Error(path === '/session' ? 'Access token rejected.' : 'Session expired.');
      if (response.status === 403) throw Error('You do not have permission for this action.');
      if (response.status === 409) throw Error('This record changed. Refresh and check your edits before retrying.');
      if (result?.error?.code === 'expired') throw Error('This event has passed its retention period.');
      if (response.status === 410) throw Error('The list changed. Refresh to see the latest results.');
      throw Error(result?.error?.message || result?.error?.code || 'Request failed (' + response.status + ')');
    }
    if (path === '/session' || path === '/access') this.csrf = result?.csrf || this.csrf;
    return result;
  }

  async projects(): Promise<Project[]> {
    const projects: Project[] = [];
    let cursor = '';
    do {
      const page = await this.request<{items: Project[]; next_cursor?: string}>(
        '/projects' + (cursor ? '?cursor=' + encodeURIComponent(cursor) : '')
      );
      projects.push(...page.items);
      cursor = page.next_cursor ?? '';
    } while (cursor);
    return projects;
  }
}
export function link(project: string, params = new URLSearchParams(), issue = '', event = '') {
  const qs = new URLSearchParams(params);
  qs.set('project', project);
  if (issue) qs.set('issue', issue); else qs.delete('issue');
  if (event) qs.set('event', event); else qs.delete('event');
  return '#' + qs.toString();
}
