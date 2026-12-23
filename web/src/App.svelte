<script lang="ts">
  import { onMount } from 'svelte';
  import { Session, link, message, type Access, type Project } from './api';
  import Storage from './Storage.svelte';
  import Feedback from './Feedback.svelte';
  import Releases from './Releases.svelte';
  import Feed from './Feed.svelte';
  import Detail from './Detail.svelte';
  import Icon from './Icon.svelte';

  let token = $state('');
  let access = $state<Access>();
  let projects = $state<Project[]>([]);
  let pending = $state(true);
  let error = $state('');
  let route = $state(location.hash);
  let query = $derived(new URLSearchParams(route.slice(1)));
  let selected = $derived(query.get('project') || projects[0]?.project_id || '');
  let project = $derived(projects.find(p => p.project_id === selected));
  let issue = $derived(query.get('issue') || '');
  let dialog = $state<HTMLDialogElement>();
  let mode = $state<'create' | 'permissions'>('permissions');
  let projectId = $state('');
  let projectName = $state('');
  let modalError = $state('');
  let busy = $state(false);
  let client = $state.raw(new Session(expired));

  function expired() {
    access = undefined;
    projects = [];
    dialog?.close();
    if (!pending) error = 'Session expired. Sign in again.';
    client = new Session(expired);
  }
  async function connect(login = false) {
    pending = true;
    error = '';
    try {
      if (login) {
        const secret = token.trim();
        token = '';
        await client.request('/session', 'POST', { token: secret });
      }
      const user = await client.request<Access>('/access');
      projects = await client.projects();
      access = user;
    } catch (e) {
      if (login || message(e) !== 'Session expired.') error = message(e);
    } finally { pending = false; }
  }
  async function signOut() {
    try {
      await client.request('/session', 'DELETE');
      expired();
      error = '';
      history.replaceState(null, '', location.pathname);
      route = '';
    } catch (e) { error = message(e); }
  }
  function show(next: typeof mode) {
    mode = next;
    projectId = projectName = modalError = '';
    dialog?.showModal();
  }
  async function createProject() {
    busy = true;
    modalError = '';
    try {
      const id = projectId.trim();
      await client.request('/projects', 'POST', {project_id: id, name: projectName.trim()});
      projects = await client.projects();
      location.hash = link(id);
      dialog?.close();
    } catch (e) { modalError = message(e); }
    finally { busy = false; }
  }
  onMount(() => { void connect(); });
</script>

<svelte:window onhashchange={() => { route = location.hash; window.scrollTo(0,0); }} />
<svelte:head><title>{access ? (project?.name ?? 'Projects') : 'Sign in'} · Shnir</title></svelte:head>
{#snippet brand()}
  <div class="brand">
    <svg aria-hidden="true" width="36" height="36" viewBox="0 0 36 36" fill="currentColor">
      <path d="M3 9 18 1l15 8-7 4-8-4-7 4 22 11v4l-15 8-15-8 7-4 8 4 7-4L3 13Z"/>
      <path opacity=".6" d="m3 17 7 3.5L3 24Zm30-4.5-7 3.5 7 3.5Z"/>
    </svg>
    Shnir
  </div>
{/snippet}
{#if !access}
  <main class="welcome">
    <section class="signin">
      <div class="art">
        {@render brand()}
        <svg class="wave" viewBox="0 0 460 340" aria-hidden="true" fill="none">
          {#each Array(36) as _, i}
            <path transform={'translate(0 '+(i*5.4)+')'} stroke={i === 17 ? '#d5fff3' : '#53e6c6'}
              stroke-width={i === 17 ? 2.4 : 1.15}
              opacity={1 - Math.abs(17-i)/25}
              d={'M-20 89 h65 l20 -12 23 28 24 -39 31 43 23 -20 h18 l19 -28 18 52 24 -'+(99-Math.abs(17-i)*3)+' 22 '+(145-Math.abs(17-i)*4)+' 26 -90 23 20 h22 l18 -14 28 28 20 -14 H500'}/>
          {/each}
        </svg>
        <div class="art-caption"><span class="dot"></span> Application diagnostics</div>
      </div>
      <form class="auth" onsubmit={e => {e.preventDefault(); void connect(true)}}>
        <div class="kicker"><Icon name="lock" size={14} /> Private workspace</div>
        <h1>Sign in</h1>
        <p>Use a token issued by your Shnir administrator.</p>
        <label>Access token
          <input type="password" bind:value={token} required autocomplete="off" spellcheck="false" placeholder="Paste your token" />
        </label>
        {#if error}<p class="danger" role="alert">{error}</p>{/if}
        <button class="primary" disabled={pending || !token.trim()}>{pending ? 'Connecting…' : 'Sign in'} <Icon name="next" /></button>
        <small class="host">{location.host}</small>
      </form>
    </section>
  </main>
{:else}
  <header>
    <div class="shell bar">
      {@render brand()}
      <div class="project-menu">
        <Icon name="project" />
        <select aria-label="Project" value={selected} onchange={e => location.hash = link(e.currentTarget.value)}>
          {#if !project}<option value={selected}>Select project</option>{/if}
          {#each projects as p}
            <option value={p.project_id}>{p.name}{p.archived ? ' (archived)' : ''}</option>
          {/each}
        </select>
        {#if access.role === 'admin'}<button aria-label="New project" title="New project" onclick={() => show('create')}><Icon name="plus"/></button>{/if}
      </div>
      <div class="account">
        {#if access.role === 'admin'}<a href={link(selected,new URLSearchParams({view:'server'}))}>Server</a>{/if}
        <button class="flat" aria-label="Permissions" title="Permissions" onclick={() => show('permissions')}>
          <span class="avatar">{access.actor_id.slice(0,1).toUpperCase()}</span>
          <span class="actor">{access.actor_id}</span>
        </button>
        <button class="flat" aria-label="Sign out" title="Sign out" onclick={signOut}><Icon name="exit"/></button>
      </div>
    </div>
  </header>
  <main class="shell workspace">
    {#if error}<p class="danger" role="alert">{error}</p>{/if}
    {#if query.get('view')==='server' && access.role==='admin'}
      <Storage {client} {project} reload={async()=>{projects=await client.projects();}}/>
    {:else if !project}
      <section class="panel empty">
        <Icon name="folder" size={32} />
        {#if selected}
          <h1>Project unavailable</h1>
          <p>Choose an accessible project from the menu.</p>
        {:else}
          <h1>No projects yet</h1>
          {#if access.role === 'admin'}
            <button class="primary" onclick={() => show('create')}><Icon name="plus"/> Create a project</button>
          {:else}<p>Ask an administrator for access to a project.</p>{/if}
        {/if}
      </section>
    {:else}
      {#if !issue}
        <nav class="tabs" aria-label="Project views">
          {#each [['issues','Issues'],['overview','Overview'],['releases','Releases'],['feedback','Feedback']] as [id,title]}
            <a class:current={(query.get('view')??'issues')===id} href={link(project.project_id,new URLSearchParams({view:id}))}>{title}</a>
          {/each}
        </nav>
      {/if}
      {#key route + ':' + project.project_id}
        {#if issue}
          <Detail {client} {access} {project} {query} {issue} />
        {:else if query.get('view')==='feedback'}
          <Feedback {client} {access} {query} project={project.project_id} archived={project.archived} />
        {:else if ['overview','releases'].includes(query.get('view')??'')}
          <Releases {client} project={project.project_id} {query} />
        {:else}
          <Feed {client} {project} {query} />
        {/if}
      {/key}
    {/if}
  </main>
  <dialog bind:this={dialog} aria-labelledby="modal-heading">
    <div class="between"><h2 id="modal-heading">{mode === 'permissions' ? 'Permissions' : 'New project'}</h2>
      <button class="flat" aria-label="Close" onclick={() => dialog?.close()}><Icon name="close"/></button>
    </div>
    {#if mode === 'permissions'}
      <dl>
        <dt>Actor</dt><dd>{access.actor_id}</dd>
        <dt>Role</dt><dd>{access.role}</dd>
        <dt>Project</dt><dd>{access.project_id || 'All projects'}</dd>
        <dt>Scopes</dt><dd>{access.scopes?.join(', ') || 'None'}</dd>
      </dl>
    {:else}
      <form onsubmit={e => {e.preventDefault(); void createProject()}}>
        <label>Name <input required maxlength="128" bind:value={projectName} placeholder="Tide" /></label>
        <label>Project ID <input required maxlength="128" bind:value={projectId} placeholder="tide" spellcheck="false" /></label>
        {#if modalError}<p class="danger" role="alert">{modalError}</p>{/if}
        <button class="primary" disabled={busy || !projectId.trim() || !projectName.trim()}>Create project</button>
      </form>
    {/if}
  </dialog>
{/if}
