<script lang="ts">
  import { onMount } from 'svelte';
  import { Session, api, link, message, pathPart, time, type Project, type Access, type Detail, type Diagnostic, type EventSummary } from './api';
  import Icon from './Icon.svelte';
  let { client, access, project, issue, query }: {
    client: Session; access: Access; project: Project; issue: string; query: URLSearchParams
  } = $props();
  const transitions: Record<string, string[]> = {
    New: ['Open','Investigating','Resolved','Ignored'],
    Open: ['Investigating','Resolved','Ignored'],
    Investigating: ['Open','Resolved','Ignored'],
    Regressed: ['Open','Investigating','Resolved','Ignored'],
    Resolved: ['Open','Archived'],
    Ignored: ['Open','Archived'],
    Archived: ['Open']
  };
  let details = $state<Detail>();
  let event = $state<Diagnostic>();
  let pending = $state(false);
  let saving = $state(false);
  let error = $state('');
  let saveError = $state('');
  let status = $state('');
  let owner = $state('');
  let fix = $state('');
  let older = $state('');
  let loadingOlder = $state(false);
  let canWrite = $derived(!project.archived && ['operator','admin'].includes(access.role));
  let canReadRaw = $derived(access.scopes?.includes('raw.read'));
  let base = $derived('/projects/' + pathPart(project.project_id));
  let back = $derived(link(project.project_id, query));

  async function olderEvents(cursor?: string) {
    if (!details || loadingOlder) return;
    loadingOlder = true;
    try {
      const page = await client.request<{items: EventSummary[]; next_cursor?: string}>(
        base + '/operations/list_events', 'POST', {issue_id: issue, limit: 100, cursor}
      );
      const ids = new Set(details.events.map(item => item.event_id));
      details.events = [...details.events, ...page.items.filter(item => !ids.has(item.event_id))];
      older = page.next_cursor ?? '';
    } catch (e) { error = message(e); }
    finally { loadingOlder = false; }
  }

  async function load() {
    pending = true;
    older = '';
    saveError = error = '';
    event = undefined;
    try {
      const row = await client.request<Detail>(base + '/issues/' + pathPart(issue));
      details = row;
      status = row.status;
      owner = row.owner || '';
      fix = '';
      const wanted = query.get('event') || row.events[0]?.event_id;
      if (wanted) {
        const selected = await client.request<Diagnostic>(base + '/events/' + pathPart(wanted));
        if (selected.issue_id !== issue) throw Error('Event unavailable in this issue.');
        if (!row.events.some(e => e.event_id === wanted)) details.events = [selected, ...row.events];
        event = selected;
      }
      if (row.events.length >= 50 && row.count > row.events.length) await olderEvents();
    } catch (e) { error = message(e); }
    finally { pending = false; }
  }
  async function save() {
    if (!details || !canWrite || saving) return;
    saving = true;
    saveError = '';
    try {
      await client.request(base + '/issues/' + pathPart(issue), 'PATCH', {
        status, owner: owner.trim(), fix_build_id: status === 'Resolved' && fix.trim() || undefined
      }, details.revision);
      await load();
    } catch (e) { saveError = message(e); }
    finally { saving = false; }
  }
  onMount(() => { void load(); });
</script>

<div class="between">
  <a class="crumb" href={back}><Icon name="back"/> Issues</a>
  <button onclick={load} disabled={pending || saving || loadingOlder}><Icon name="refresh"/> Refresh</button>
</div>
{#if pending}<p role="status">Loading report…</p>{/if}
{#if error}<p class="danger" role="alert">{error}</p>{/if}
{#if details}
  <section class="headline">
    <div class="kicker"><span class="severity" data-level={details.severity}>{details.severity}</span>
      {details.kind} / {details.issue_id} <span class="badge" data-status={details.status}>{details.status}</span>
    </div>
    <h1>{details.title || details.issue_id}</h1>
    <p>{details.count} {details.count === 1 ? 'event' : 'events'} · First seen {time(details.first_seen)} · Last {time(details.last_seen)} UTC</p>
  </section>
  <div class="columns">
    <div class="group">
      <section class="panel box">
        <h2>Event</h2>
        {#if details.events.length}
          <select aria-label="Event" value={event?.event_id || query.get('event') || details.events[0].event_id}
            onchange={e => location.hash = link(project.project_id, query, issue, e.currentTarget.value)}>
            {#each details.events as ev}
              <option value={ev.event_id}>{time(ev.occurred_at)} UTC / {ev.event_id}</option>
            {/each}
          </select>
          {#if older}<button disabled={loadingOlder} onclick={() => olderEvents(older)}>Load older events</button>{/if}
        {:else}<p>No retained events.</p>{/if}
        {#if event}
          <dl>
            <dt>State</dt><dd>{event.state}</dd>
            <dt>Environment</dt><dd>{event.environment}</dd>
            <dt>Build</dt><dd>{event.build_id || 'Unknown'}</dd>
            {#if event.source}<dt>Source</dt><dd>{event.source}</dd>{/if}
            {#if event.grouping}<dt>Grouped by</dt><dd>{event.grouping.basis} · v{event.grouping.version}</dd>{/if}
            {#if event.channel}<dt>Channel</dt><dd>{event.channel}</dd>{/if}
            {#if event.session_id}<dt>Session</dt><dd>{event.session_id}</dd>{/if}
          </dl>
          {#if event.exception?.type}<h3>{event.exception.type}</h3>{/if}
          {#if event.exception?.message || event.message || event.reason}
            <pre>{event.exception?.message || event.message || event.reason}</pre>
          {/if}
        {/if}
      </section>
      {#if event}
        <section class="panel box">
          <h2><Icon name="stack"/> Stack trace</h2>
          {#each event.exception?.frames ?? [] as frame, idx}
            <div class="frame">
              <small>#{idx}</small>
              <div><code>{frame.function || frame.module || 'Unknown function'}</code>
                <small>{frame.file || frame.module || event.exception?.module || 'Unknown file'}{frame.line ? ':'+frame.line : ''} {frame.rva || ''}</small>
              </div>
            </div>
          {:else}<p>No frames in this report.</p>{/each}
        </section>
        <section class="panel box">
          <h2>Breadcrumbs</h2>
          {#each event.breadcrumbs ?? [] as item}
            <div class="entry"><time datetime={item.at}>{time(item.at)} UTC</time><b>{item.category}</b> {item.action}</div>
          {:else}<p>No recorded actions.</p>{/each}
        </section>
        <section class="panel box">
          <h2>Attachments</h2>
          {#each event.attachments ?? [] as file}
            <div class="entry between">
              <div><b>{file.kind}</b> · {file.size.toLocaleString('en-US')} bytes<small>{file.file_id} / {file.state}</small></div>
              {#if file.state === 'available' && canReadRaw}
                <a class="crumb" href={api + base + '/events/' + pathPart(event.event_id) + '/attachments/' + pathPart(file.file_id)} download><Icon name="download"/>Download</a>
              {:else if file.state === 'available'}<small>Restricted</small>{/if}
            </div>
          {:else}<p>No files attached.</p>{/each}
        </section>
      {/if}
    </div>
    <aside class="group">
      <section class="panel box">
        <h2>Assignment</h2>
        {#if details.fix_build_id}<p>Fix build · {details.fix_build_id}</p>{/if}
        {#if canWrite}
          <form onsubmit={e => { e.preventDefault(); void save(); }}>
            <label>Status
              <select bind:value={status}>
                {#each [details.status, ...(transitions[details.status] || [])] as value}
                  <option {value}>{value}</option>
                {/each}
              </select>
            </label>
            <label>Owner <input bind:value={owner} placeholder="Unassigned" maxlength="128" /></label>
            {#if status === 'Resolved' && details.status !== 'Resolved'}
              <label>First fixed build <input bind:value={fix} placeholder="Optional" /></label>
            {/if}
            {#if saveError}<p class="danger" role="alert">{saveError}</p>{/if}
            <button class="primary" disabled={saving || pending || (status === details.status && owner.trim() === (details.owner || ''))}>
              {saving ? 'Saving…' : 'Save changes'}
            </button>
          </form>
        {:else}<p>{details.owner || 'Unassigned'} · Read only</p>{/if}
      </section>
      {#if event}
        <section class="panel box">
          <h2>Tags</h2>
          <dl>
            {#each Object.entries(event.tags ?? {}) as [key,value]}
              <dt>{key}</dt><dd>{value}</dd>
            {:else}<dd>No tags.</dd>{/each}
          </dl>
        </section>
      {/if}
      <section class="panel box">
        <h2>History</h2>
        {#each details.history ?? [] as item}
          <div class="entry">
            <time datetime={item.at}>{time(item.at)} UTC</time>
            <b>{item.status}</b> · {item.actor_id}{item.owner ? ' → '+item.owner : ''}
          </div>
        {:else}<p>No status changes.</p>{/each}
      </section>
    </aside>
  </div>
{/if}
