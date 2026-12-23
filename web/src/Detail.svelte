<script lang="ts">
  import { onMount } from 'svelte';
  import { Session, api, link, message, pathPart, time, type Project, type Access, type Detail, type Diagnostic, type EventSummary } from './api';
  import Proposals from './Proposals.svelte';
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
  let queued = $state(false);
  async function reprocess() {
    if (!event || !canWrite || saving) return;
    saving = true;
    saveError = '';
    try {
      await client.request(base + '/events/' + pathPart(event.event_id) + '/reprocess', 'POST');
      queued = true;
    } catch (e) { saveError = message(e); }
    finally { saving = false; }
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
      {details.kind} / {details.issue_id} <span class="badge" data-status={details.status} title="Issue group status">{details.status}</span>
    </div>
    <h1>{details.title || details.issue_id}</h1>
    <p>{details.count} {details.count === 1 ? 'event' : 'events'} · First seen {time(details.first_seen)} · Last {time(details.last_seen)} UTC</p>
  </section>
  <Proposals {client} project={project.project_id} {issue} {canWrite}/>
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
          {#if event.trace}
            {@const trace = event.trace}
            <p><b>{trace.status}</b> · Analysis {trace.version} · {trace.reason.replaceAll('_',' ')}</p>
            {#if trace.recommendation !== 'none'}<p>{trace.recommendation.replaceAll('_',' ')}</p>{/if}
            {#if trace.stack_complete === false}<small>Unwind incomplete</small>{/if}
            {#if canWrite}
              {#if queued}<button onclick={() => { queued = false; load(); }}>Refresh analysis</button>
              {:else}<button disabled={saving} onclick={reprocess}>Reprocess event</button>{/if}
            {/if}
          {/if}
          {#each event.exception?.frames ?? [] as frame, idx}
            <div class="frame">
              <small>#{idx}</small>
              <div><code>{frame.function || frame.module || 'Unknown function'}</code>
                <small>{frame.file || frame.module || event.exception?.module || 'Unknown file'}{frame.line ? ':'+frame.line : ''} {frame.rva != null ? '· RVA 0x' + Number(frame.rva).toString(16) : ''}</small>
                {#if frame.file && frame.line && frame.project !== false && event.build?.sources.length}
                  <a href="#build-sources" onclick={e=>{e.preventDefault();document.getElementById('build-sources')?.scrollIntoView();}}>Pinned sources for {event.build_id}</a>
                {/if}
                <small>{frame.project ? 'Project · ' : ''}{frame.quality || ''}</small>
              </div>
            </div>
          {:else}<p>No frames in this report.</p>{/each}
        </section>
        <section class="panel box">
          {#if event.trace?.modules.length}
            <details><summary>Loaded modules ({event.trace.modules.length})</summary>
              {#each event.trace.modules as m}
                <p>{m.module} <small>{m.debug_id || 'No debug ID'}</small></p>
              {/each}
            </details>
          {/if}
          {#if event.build}
            {@const build = event.build}
            <h2 id="build-sources">Build provenance</h2>
            <dl>
              <dt>Release</dt><dd>{build.release} · {build.platform}</dd>
              {#if build.ci}
                <dt>Run</dt><dd>{#if build.run_url}<a href={build.run_url} rel="noreferrer" target="_blank">{build.ci.run_id}</a>{:else}{build.ci.run_id}{/if}</dd>
                <dt>Attempt</dt><dd>{build.ci.attempt_id}</dd>
              {/if}
              {#if build.package}
                <dt>Package</dt><dd>{build.package.name} · {build.package.size} bytes</dd>
                <dt>SHA-256</dt><dd><code>{build.package.sha256}</code></dd>
              {/if}
              <dt>Channel</dt><dd>{build.channel || 'No recorded assignment'}</dd>
              {#each build.sources as source}
                <dt>{source.kind} · {source.root}</dt><dd>{source.instance?source.instance+' · ':''}{source.commit ?? source.depot + (source.branch ? '/' + source.branch : '') + ' @ ' + source.revision}{#if source.shelf_id} · shelf {source.shelf_id} v{source.shelf_version}{/if}</dd>
              {:else}<dt>Source</dt><dd>No pinned revision</dd>{/each}
              {#each build.modules as m}
                <dt>{m.name}</dt><dd>{m.image ? 'Image verified' : 'Missing image'} · {m.pdb ? 'PDB verified' : 'Missing PDB'}<small>{m.debug_id}</small></dd>
              {/each}
            </dl>
          {/if}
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
      {#if details.potask}
        {@const qa=details.potask}
        <section class="panel box">
          <h2>POTaskUHA · {qa.task_key}</h2>
          {#if qa.recheck}<p class="danger">Crash returned · recheck the linked task</p>{/if}
          <p>QA · <b>{qa.result.replaceAll('_',' ')}</b> · {qa.profile}</p>
          <dl>
            <dt>Test build</dt><dd>{qa.build_id} · {qa.platform}</dd>
            <dt>Smelter</dt><dd>{qa.ci.run_id} · attempt {qa.ci.attempt_id}</dd>
            {#each qa.required as check}
              <dt>{check==='gpu'?'GPU':check}</dt><dd>{qa.checks[check]??'pending'}</dd>
            {/each}
          </dl>
          <details><summary>Package and QA history</summary>
            <p>SHA-256 · <code>{qa.sha256}</code></p>
            <p>Cycle · {qa.cycle_id} · rev {qa.revision}</p>
            {#each qa.previous as prior}
              <p>{prior.build_id} · {prior.profile} · {prior.result.replaceAll('_',' ')} · rev {prior.revision}</p>
            {/each}
          </details>
        </section>
      {/if}
      <section class="panel box">
        <h2>Issue group</h2>
        <small>Status applies to this group, not to an individual report.</small>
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
