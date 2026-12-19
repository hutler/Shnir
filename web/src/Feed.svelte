<script lang="ts">
  import { onMount } from 'svelte';
  import { Session, link, message, pathPart, statuses, time, type Project, type Issue } from './api';
  import Icon from './Icon.svelte';
  let { client, project, query }: { client: Session; project: Project; query: URLSearchParams } = $props();
  const kinds = ['crash','error','warning','assert','ensure','hang','recovered','feedback','diagnostic'];
  const fields = { environment: 'Environment', build_id: 'Build ID', channel: 'Channel', module: 'Module', tag: 'Tag (key:value)' };
  const filterKeys = ['q', 'kind', 'status', ...Object.keys(fields), 'from', 'to', 'source'];
  let filters = $derived(new URLSearchParams(Array.from(query.entries()).filter(([k,v]) => filterKeys.includes(k) && v)));
  let items = $state<Issue[]>([]);
  let pending = $state(false);
  let error = $state('');
  let cursor = $state('');
  let expand = $derived([...filters.keys()].some(k => !['q','kind','status'].includes(k)));
  let form: HTMLFormElement;

  async function load(append = false) {
    if (pending) return;
    pending = true;
    error = '';
    try {
      const qs = new URLSearchParams(filters);
      qs.set('limit', '30');
      if (append && cursor) qs.set('cursor', cursor);
      const data = await client.request<{items: Issue[]; next_cursor?: string}>('/projects/' + pathPart(project.project_id) + '/issues?' + qs);
      items = append ? [...items, ...data.items] : data.items;
      cursor = data.next_cursor ?? '';
    } catch (e) { error = message(e); }
    finally { pending = false; }
  }
  function apply() {
    const data = new FormData(form);
    const qs = new URLSearchParams();
    for (const k of filterKeys) {
      const v = String(data.get(k) || '').trim();
      if (v) qs.set(k, k === 'from' || k === 'to' ? new Date(v + 'Z').toISOString() : v);
    }
    const next = link(project.project_id, qs);
    if (location.hash === next) void load();
    else location.hash = next;
  }
  onMount(() => { void load(); });
</script>

<div class="between heading">
  <div>
    <div class="kicker"><Icon name="project" size={14} />{project.name}{project.archived ? ' · Archived' : ''}</div>
    <h1>Issues</h1>
  </div>
  <button onclick={() => load()} disabled={pending}><Icon name="refresh" /> Refresh</button>
</div>
<form bind:this={form} class="filters" onsubmit={e => {e.preventDefault(); apply()}}>
  <div class="search-row">
    <div class="search">
      <Icon name="search" />
      <input type="search" maxlength="120" autocomplete="off" name="q" value={filters.get('q') || ''} placeholder="Search issues" aria-label="Search issues" />
    </div>
    <select aria-label="Status" name="status" onchange={apply}>
      <option value="">All statuses</option>
      {#each statuses as s}<option value={s} selected={filters.get('status') === s}>{s}</option>{/each}
    </select>
    <select aria-label="Kind" name="kind" onchange={apply}>
      <option value="">All kinds</option>
      {#each kinds as k}<option value={k} selected={filters.get('kind') === k}>{k}</option>{/each}
    </select>
    <button type="button" aria-expanded={expand} onclick={() => expand = !expand}><Icon name="filters"/> Filters</button>
    <button class="primary">Search</button>
  </div>
  <div class="advanced" hidden={!expand}>
    {#each Object.entries(fields) as [key,title]}
      <label>{title}<input name={key} value={filters.get(key) || ''}/></label>
    {/each}
    <label>Source
      <select name="source">
        <option value="">All sources</option>
        {#each ['client','trusted'] as s}<option value={s} selected={filters.get('source') === s}>{s}</option>{/each}
      </select>
    </label>
    {#each ['from','to'] as key}
      <label>{key === 'from' ? 'From (UTC)' : 'Until (UTC)'}
        <input type="datetime-local" name={key} value={filters.get(key)?.slice(0,16) || ''}/>
      </label>
    {/each}
  </div>
</form>
<div class="between meta">
  <span aria-live="polite">{pending ? 'Loading…' : items.length === 1 && !cursor ? '1 issue' : items.length + (cursor ? '+' : '') + ' issues'}</span>
  {#if filters.size}
    <a href={link(project.project_id)}>Clear filters ({filters.size})</a>
  {:else}
    <span>Last seen first · UTC</span>
  {/if}
</div>
{#if error}<p class="danger" role="alert">{error}</p>{/if}
<section class="panel" aria-label="Issue list" aria-busy={pending}>
  {#if items.length}
    <div class="list-row labels" aria-hidden="true">
      <span>Issue</span><span>Status</span><span>Events</span><span>Last seen · UTC</span><span>Owner</span>
    </div>
    {#each items as item}
      <a class="list-row issue" href={link(project.project_id, filters, item.issue_id)} data-issue={item.issue_id}>
        <div class="subject">
          <span class="severity" data-level={item.severity} title={item.severity}><Icon name="issue" size={19}/></span>
          <div>
            <strong>{item.title || item.issue_id}</strong>
            <small>{item.issue_id} · {item.kind} · {item.severity}</small>
          </div>
        </div>
        <span class="badge" data-status={item.status}>{item.status}</span>
        <b class="events">{item.count.toLocaleString('en-US')}</b>
        <time title={item.last_seen} datetime={item.last_seen}>{time(item.last_seen)}</time>
        <span class="owner">{item.owner || 'Unassigned'}</span>
      </a>
    {/each}
    {#if cursor}<div class="more"><button onclick={() => load(true)} disabled={pending}>Load more</button></div>{/if}
  {:else if !error}
    <div class="empty">
      <Icon name="empty" size={34} />
      <h2>{pending ? 'Loading issues…' : filters.size ? 'No matching issues' : 'No issues yet'}</h2>
      {#if !pending}<p>{filters.size ? 'Try another search or clear the filters.' : 'New reports will appear here after processing.'}</p>{/if}
    </div>
  {/if}
</section>
