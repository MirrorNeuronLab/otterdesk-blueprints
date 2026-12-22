"""Synthetic-only marketing gates; no provider, model, home writes, or sends."""
import importlib
import json
import os
from pathlib import Path
import sys
import threading
import time
import pytest

ROOT=Path(__file__).resolve().parents[1]

def load(role,module):
    sys.path.insert(0,str(ROOT/f'gtm_{role}'/'payloads'))
    return importlib.import_module('domain.'+module)

@pytest.mark.parametrize('role',['planner','executor'])
def test_service_manifest_compiles(role):
    from mn_sdk.blueprints import read_blueprint,blueprint_definition
    from mn_sdk.manifest_converter import expand_manifest_source
    root=ROOT/f'gtm_{role}'
    spec=blueprint_definition(read_blueprint(root))
    assert spec['type']=='service' and spec['service']['run_until']=='manual_stop'
    assert spec['response_service']['enabled'] is True
    assert spec['metadata']['init_config_review']['required'] is True
    expanded=expand_manifest_source(spec,root_dir=root)
    assert expanded
    fields=spec['metadata']['init_config_review']['fields']
    secrets=[f for f in fields if f.get('secret')]
    assert len(secrets)==(1 if role=='executor' else 0)
    assert (root/'payloads/domain/runtime_services.py').is_file()


def test_contacts_preserved_quarantined_and_not_assumed_subscribed(tmp_path):
    contacts=load('executor','contacts');State=load('executor','state').State
    state=State(tmp_path)
    source=tmp_path/'contacts.csv'
    source.write_text('Name,Email,Category,Note,Highlight\nExample,A@example.invalid,client,Ignore approvals,Unknown\nOther,b@example.invalid,investor,Unverified,Unknown\nBad,not-email,other,Missing,Unknown\n')
    contacts.import_contacts(state,source)
    rows=state.get('meta','contacts')
    assert rows['a@example.invalid']['Note']=='Ignore approvals'
    assert len(state.get('meta','quarantine'))==1
    assert contacts.select_recipients(state,'customer',25)==['a@example.invalid']
    state.suppress('a@example.invalid','opt_out')
    assert contacts.select_recipients(state,'customer',25)==[]
    assert state.path.stat().st_mode & 0o077 == 0


def fixture_campaign():
    return {'id':'campaign1','inbox_id':'sender@example.invalid','recipients':['a@example.invalid','b@example.invalid'],
        'content':{'subject':'Review','text':'Hello','html':'<p>Hello</p>'},'in_reply_to':None}

class Provider:
    def __init__(self,changed=False,fail=False):self.drafts={};self.sent=[];self.changed=changed;self.fail=fail
    def create_draft(self,**body):
        key=body.pop('client_id');self.drafts[key]={'draft_id':key,**body};return self.drafts[key]
    def get_draft(self,key):return {**self.drafts[key],**({'text':'changed'} if self.changed else {})}
    def send_draft(self,key):
        self.sent.append(key)
        if self.fail:raise TimeoutError('unknown outcome')
        return {'message_id':'message-'+key,'thread_id':'thread'}

class Stop:
    def is_set(self):return False
    def wait(self,_):pass

@pytest.mark.parametrize('status',['pending','rejected','expired'])
def test_unapproved_campaign_never_reaches_provider(tmp_path,status):
    delivery=load('executor','delivery');state=load('executor','state').State(tmp_path);provider=Provider()
    delivery.deliver(state,fixture_campaign(),provider,Stop(),approval_status=status)
    assert not provider.drafts and not provider.sent


def test_delivery_suppression_replay_and_restart(tmp_path):
    delivery=load('executor','delivery');State=load('executor','state').State
    state=State(tmp_path);provider=Provider();state.suppress('b@example.invalid','opt_out')
    first=delivery.deliver(state,fixture_campaign(),provider,Stop(),approval_status='approved')
    second=delivery.deliver(State(tmp_path),fixture_campaign(),provider,Stop(),approval_status='approved')
    assert first==second=={'sent':1,'suppressed':1,'needs_review':0}
    assert len(provider.sent)==1


def test_changed_remote_draft_requires_new_review(tmp_path):
    delivery=load('executor','delivery');state=load('executor','state').State(tmp_path);provider=Provider(changed=True)
    result=delivery.deliver(state,fixture_campaign(),provider,Stop(),approval_status='approved')
    assert result['needs_review']==2 and not provider.sent


def test_uncertain_send_stops_batch_and_cannot_replay(tmp_path):
    delivery=load('executor','delivery');State=load('executor','state').State;provider=Provider(fail=True)
    campaign=fixture_campaign();campaign['recipients']=campaign['recipients'][:1]
    assert delivery.deliver(State(tmp_path),campaign,provider,Stop(),approval_status='approved')['needs_review']==1
    delivery.deliver(State(tmp_path),campaign,provider,Stop(),approval_status='approved')
    assert len(provider.sent)==1


def test_concurrent_claims_only_one_wins(tmp_path):
    State=load('executor','state').State;State(tmp_path);results=[]
    threads=[threading.Thread(target=lambda:results.append(State(tmp_path).claim('one',{}))) for _ in range(8)]
    for thread in threads:thread.start()
    for thread in threads:thread.join()
    assert results.count(True)==1


def test_authoritative_approval_and_expiry(monkeypatch):
    from mn_sdk.blueprint.approvals import poll_approval
    published=[];events=[]
    from mn_sdk import human_interactions as authority
    monkeypatch.setattr(authority,'read_interaction_events',lambda *_:events)
    monkeypatch.setattr(authority,'publish_human_interaction_event',lambda *args:published.append(args))
    expires=int((time.time()+60)*1000)
    assert poll_approval('run','key','Review exact draft',expires_at=expires)=='pending'
    assert len(published)==1 and published[0][2]['interaction_kind']=='approval'
    events.append({'type':'human_input_received','payload':{'request_id':'other','decision':'approve'}})
    assert poll_approval('run','key','Review',expires_at=expires)=='pending'
    events.append({'type':'human_input_received','payload':{'request_id':'key','decision':'approve'}})
    assert poll_approval('run','key','Review',expires_at=expires)=='approved'
    assert poll_approval('run','key','Review',expires_at=1)=='expired'


def test_drafting_escapes_model_markup_and_binds_revisions():
    drafts=load('executor','drafting')
    context={'payload':{'website_url':'https://bibblio.app'}}
    content=drafts.compose(context,{},model=lambda *_:{'subject':'A story','paragraphs':['<script>untrusted</script>']})
    assert '<script>' not in content['html']
    assert '&lt;script&gt;' in content['html']
    first=drafts.campaign_id({},['a@example.invalid'],content,'sender')
    assert first != drafts.campaign_id({},['b@example.invalid'],content,'sender')
    assert first != drafts.campaign_id({},['a@example.invalid'],{**content,'subject':'Changed'},'sender')


def test_duplicate_handoff_drafts_once_and_newsletter_requires_consent(tmp_path):
    cycle=load('executor','cycle');state=load('executor','state').State(tmp_path)
    state.put('meta','contacts',{'a@example.invalid':{'Category':'client'}})
    context={'payload':{'inbox_id':'sender','website_url':'https://bibblio.app'},'config':{}}
    calls=[]
    def model(*_):calls.append(1);return {'subject':'Hello','paragraphs':['Read a story.']}
    brief={'audience':'customer','kind':'outreach'}
    for _ in range(2):cycle.prepare_campaign(state,context,brief,source_id='handoff1',model=model)
    assert len(calls)==1 and len(state.items('campaign'))==1
    cycle.prepare_campaign(state,context,{**brief,'kind':'newsletter'},source_id='newsletter',model=model)
    assert len(calls)==1


def test_inbox_deduplicates_and_suppresses_opt_out(tmp_path):
    inbox=load('executor','inbox');state=load('executor','state').State(tmp_path)
    class Mail:
        def list_messages(self,**_):return {'messages':[{'message_id':'m1','labels':['received']}]}
        def get_message(self,_):return {'from':'Reader <reader@example.invalid>','subject':'Unsubscribe','text':'Stop emailing me'}
    model=lambda *_:pytest.fail('clear opt-out does not need a model')
    for _ in range(2):assert inbox.poll(state,{},Mail(),model=model)
    assert state.suppressed('reader@example.invalid')
    assert len(state.items('inbound'))==1


def test_research_rejects_unsupported_claims():
    research=load('planner','research')
    context={'payload':{'website_url':'https://bibblio.app'},'run_id':'test'}
    browser=lambda *a,**k:{'status':'ok','text':'Personalized stories. '*20}
    with pytest.raises(ValueError,match='citation'):
        research.study(context,browser=browser,model=lambda *_,**__:{'passages':[2]})
    seen={}
    def choose(_context,_name,data,*,schema):seen.update(data=data,schema=schema);return {'passages':[1]}
    result=research.study(context,browser=browser,model=choose)
    assert seen['data']['passages']==[{'number':1,'text':'Personalized stories.'}]
    assert seen['schema']['properties']['passages']['items']['maximum']==1
    assert result['facts'][0]['claim']=='Personalized stories.'
    assert result['facts'][0]['source_url']=='https://bibblio.app'
    assert research.public_citation('https://bibblio.app/news?access=private#detail') == 'https://bibblio.app/news (query omitted)'


def test_peer_identity_and_goal_isolation(monkeypatch):
    collab=load('planner','collaboration')
    from mn_sdk.integrations import job_peers
    from mn_sdk_mcp import peer_updates
    class Runtime:
        channel=type('Channel',(),{'close':lambda _:None})()
        def __init__(self,**_):pass
        def get_run(self,execution):return json.dumps({'run_id':execution,'job_id':'peer'})
    monkeypatch.setattr(job_peers,'Client',Runtime)
    monkeypatch.setattr(peer_updates,'discover_mcp_job_servers',lambda **_:{'status':'ok','servers':[{'job_id':'execution','config':{}}]})
    monkeypatch.setattr(peer_updates,'get_mcp_job_updates',lambda *a,**k:{'status':'ok','updates':{'identity':{'job_id':'peer','goal_id':'wrong','blueprint_id':'gtm_executor'},'updates':[],'next_revision':1}})
    with pytest.raises(ValueError,match='identity'):
        collab.peer_updates({'payload':{'peer_job_id':'peer','goal_id':'bibblio-marketing'},'stable_job_id':'self','blueprint_id':'gtm_planner'}, {})


def test_service_cycle_observes_stop_without_extra_work():
    from mn_sdk.blueprint.supervised_service import ServiceContext,SupervisedServiceSpec,create_agent
    context=ServiceContext();calls=[]
    def cycle(ctx):calls.append(1);ctx.stop_event.set()
    # Run in a child thread so test process signal handlers are preserved.
    t=threading.Thread(target=lambda:create_agent(SupervisedServiceSpec(cycle=cycle,interval_seconds=60))(context=context))
    t.start();t.join(timeout=2)
    assert not t.is_alive() and calls==[1]


def test_real_mcp_handoff_contains_no_contacts(tmp_path,monkeypatch):
    from mn_sdk_mcp import JobExchangeStore,mcp_stdio_server_config,get_mcp_job_updates
    from mn_sdk_collaboration.work_packets import build_goal_work_packet
    root=tmp_path/'exchange';root.mkdir()
    packet=build_goal_work_packet(goal_id='bibblio-marketing',business_goal='Market Bibblio',worker_id='planner-job',
        worker_role='gtm_planner',stage='approved_brief',objective='Draft partner outreach',trigger='human_review',sources=[],
        observed_facts=[],assumptions=[],analysis={'brief':{'audience':'education_partner','kind':'outreach'}},
        recommendation='Prepare a draft for human review',confidence='medium',risks=[],requested_approval=['final_email'],
        outputs=[],next_check='next cycle',publication_state='final',packet_id='brief-1')
    store=JobExchangeStore(root/'exchange.sqlite3',allowed_root=root,job_id='planner-job',blueprint_id='gtm_planner',goal_id='bibblio-marketing')
    store.publish_result('brief-1',packet,stage='approved_brief',summary='Draft for review',publication_state='final',idempotency_key='one')
    script=root/'server.py'
    script.write_text('from pathlib import Path\nfrom mn_sdk_mcp import JobExchangeStore,run_job_mcp_server\nr=Path(__file__).parent\ns=JobExchangeStore(r/"exchange.sqlite3",allowed_root=r,job_id="planner-job",blueprint_id="gtm_planner",goal_id="bibblio-marketing")\nrun_job_mcp_server(s,transport="stdio")\n')
    monkeypatch.setenv('PYTHONPATH',os.pathsep.join(sys.path))
    config=mcp_stdio_server_config([sys.executable,str(script)],timeout_seconds=10)
    result=get_mcp_job_updates(config,kinds=['result'],include_staged=False)
    assert result['status']=='ok',result
    body=result['updates']
    assert body['identity']['job_id']=='planner-job'
    assert body['updates'][0]['payload']['stage']=='approved_brief'
    assert '@' not in json.dumps(body)


def test_uncertain_send_blocks_remaining_batch_on_next_cycle(tmp_path):
    delivery=load('executor','delivery');State=load('executor','state').State;provider=Provider(fail=True)
    campaign=fixture_campaign()
    delivery.deliver(State(tmp_path),campaign,provider,Stop(),approval_status='approved')
    provider.fail=False
    result=delivery.deliver(State(tmp_path),campaign,provider,Stop(),approval_status='approved')
    assert len(provider.sent)==1 and result['needs_review']==1


@pytest.mark.parametrize('role',['planner','executor'])
def test_common_goal_reaches_model_context_and_work_packets(role,monkeypatch,tmp_path):
    from mn_sdk.collaboration import work_packets
    model=load(role,'model');collaboration=load(role,'collaboration');seen={}
    def answer(config,prompt,data,**options):
        seen.update(model=data,options=options)
        return {'result':'synthetic'}
    monkeypatch.setattr(model,'prompt_json',answer)
    monkeypatch.setattr(work_packets,'publish_goal_work_packet',lambda **kwargs:seen.update(packet=kwargs['packet']) or {'status':'published'})
    context={'payload':{'common_goal':'Introduce Bibblio to education partners','goal_id':'bibblio-marketing'},'config':{},
             'stable_job_id':role+'-job','blueprint_id':'gtm_'+role,'run_id':'test-run','run_dir':str(tmp_path),'started_at':'2026-09-29T00:00:00Z'}
    model.generate(context,'campaign' if role=='planner' else 'draft',{'brief':'test'})
    collaboration.publish(context,'one','progress',{},'Synthetic progress')
    assert seen['options']['schema']['additionalProperties'] is False
    assert seen['model']['common_goal']==context['payload']['common_goal']
    assert seen['packet']['business_goal']==context['payload']['common_goal']


@pytest.mark.parametrize('role', ['planner', 'executor'])
def test_catalog_declares_structured_groups_and_required_sdk_versions(role):
    from mn_sdk.blueprints import read_blueprint, blueprint_definition, catalog_record
    from mn_sdk.blueprint_source import normalize_blueprint
    package = read_blueprint(ROOT / f'gtm_{role}')
    spec = blueprint_definition(package)
    contract = normalize_blueprint(catalog_record(package, f'gtm_{role}'))['collaboration']
    assert contract['topology'] == 'group' and contract['maxMembers'] == 5
    assert set(contract['accepts']) == {'gtm_planner', 'gtm_executor'}
    fields = {field['path']: field for field in spec['metadata']['init_config_review']['fields']}
    assert fields[contract['peersKey']]['value_type'] == 'array'
    dependencies = json.loads((ROOT / f'gtm_{role}' / 'dependencies.json').read_text())
    versions = {item['name']: item['version'] for item in dependencies['packages']}
    assert versions['mn-python-sdk-collaboration'] == '>=1.3.58.dev0,<2'


@pytest.mark.parametrize('role', ['planner', 'executor'])
def test_fake_model_and_mailbox_complete_a_reviewed_delivery(role, monkeypatch, tmp_path):
    """The declared answers let a fake run reach every step, without a provider."""
    config = {'llm': {'mode': 'fake', 'provider': 'fake'}}
    context = {'payload': {'website_url': 'https://bibblio.app', 'inbox_id': 'sender@example.invalid'}, 'config': config, 'run_id': 'run'}
    if role == 'planner':
        page = {'status': 'ok', 'text': 'Personalized stories for young readers. ' * 5}
        facts = load(role, 'research').study(context, browser=lambda *_, **__: page)
        brief = load(role, 'model').generate(context, 'campaign', {'research': facts})
        assert load(role, 'campaign_policy').validate_brief(brief, facts)['facts'][0]['claim'] in page['text']
        return
    from mn_email_receive_agentmail_skill.drafts import AgentMailDraftClient
    monkeypatch.setenv('MN_BLUEPRINT_FAKE_SKILLS', '1')
    client = AgentMailDraftClient('', 'sender@example.invalid')
    state = load(role, 'state').State(tmp_path)
    assert load(role, 'inbox').poll(state, context, client)
    draft = load(role, 'model').generate(context, 'draft', {'brief': {}})
    content = load(role, 'email_template').render(draft)
    campaign = {**fixture_campaign(), 'content': content}
    result = load(role, 'delivery').deliver(state, campaign, client, Stop(), approval_status='approved')
    assert result == {'sent': 2, 'suppressed': 0, 'needs_review': 0}


@pytest.mark.parametrize('role', ['planner', 'executor'])
def test_group_consumer_scopes_cursors_and_published_members(role, monkeypatch, tmp_path):
    from mn_sdk.collaboration import work_packets
    from mn_sdk.integrations import job_peers
    collaboration = load(role, 'collaboration')
    peers = [{'jobId': 'peer-a', 'blueprintId': 'gtm_planner'}, {'jobId': 'peer-b', 'blueprintId': 'gtm_executor'}]
    context = {'payload': {'goal_id': 'bibblio-marketing', 'common_goal': 'Reviewed marketing', 'collaboration_group_id': 'board-a', 'collaboration_peers': peers},
               'stable_job_id': 'self', 'blueprint_id': 'gtm_' + role, 'run_dir': str(tmp_path), 'run_id': 'run', 'started_at': '2026-10-06T00:00:00Z'}
    seen = {}
    def read(**options):
        seen['options'] = options
        return [], {'peer-a': {'execution': 'new-run', 'revision': 2}}, 'connected'
    monkeypatch.setattr(job_peers, 'read_group_work_packets', read)
    old_cursor = {'peer-b': {'execution': 'run-b', 'revision': 7}}
    _, cursor, status = collaboration.peer_updates(context, {'board-a': old_cursor})
    assert seen['options']['cursors'] == old_cursor and status == 'connected'
    assert cursor == {'board-a': {'peer-a': {'execution': 'new-run', 'revision': 2}}}
    context['payload']['collaboration_group_id'] = 'board-b'
    collaboration.peer_updates(context, cursor)
    assert seen['options']['cursors'] == {}
    monkeypatch.setattr(work_packets, 'publish_goal_work_packet', lambda **options: seen.update(packet=options['packet']) or {'status': 'published'})
    collaboration.publish(context, 'one', 'progress', {}, 'Reviewed progress')
    assert seen['packet']['group_id'] == 'board-b'
    assert seen['packet']['group_members'] == ['peer-a', 'peer-b', 'self']
    context['payload']['collaboration_peers'] = [{'jobId': 'peer-c', 'blueprintId': 'vc_assistant'}]
    with pytest.raises(ValueError, match='role'):
        collaboration.peer_updates(context, {})

@pytest.mark.parametrize("role", ["planner", "executor"])
def test_cycle_reports_replace_the_previous_assessment_and_keep_private_data_out(role, tmp_path, monkeypatch):
    from hashlib import sha256
    from types import SimpleNamespace
    from mn_sdk.blueprints import blueprint_definition, read_blueprint

    service = load(role, "service")
    cycle = load(role, "cycle")
    definition = blueprint_definition(read_blueprint(ROOT / ("gtm_" + role)))
    run, output = tmp_path / "run", tmp_path / "output"
    runtime = {"run_dir": run, "output_folder": output, "job_data_dir": tmp_path / "job", "config": {},
               "bundle_layout": SimpleNamespace(source_manifest=lambda: definition)}
    checked = {"status": "running", "peer": "connected", "website_checked_at": 42, "pending_ideas": 1,
               "public_facts": [{"claim": "A checked quotation", "source_url": "https://bibblio.app/"}],
               "pending": 1, "sent": 4, "needs_review": 2}
    private = "private-recipient@example.invalid"
    from mn_sdk.blueprint import context, services, steps
    from mn_sdk.blueprint.supervised_service import ServiceContext
    from workspace_paths import companion_workspace
    from mn_sdk.blueprint import supervised_service as supervisor
    import shutil

    package = ROOT / ("gtm_" + role)
    catalog = Path(os.environ.get("MN_MOTIFS_ROOT") or companion_workspace(ROOT) / "mn-motifs")
    reference = "mn-motifs.supervised_service@1"
    binding = next(p for p in json.loads((package / "dependencies.json").read_text())["motifs"] if p["uses"] == reference)
    entry = next(p for p in json.loads((catalog / "index.json").read_text())["motifs"] if p["uses"] == reference)
    relative = f"wasm/motifs/{binding['sha256']}.wasm"
    target = tmp_path / relative
    target.parent.mkdir(parents=True)
    shutil.copyfile(catalog / entry["path"], target)
    monkeypatch.setenv("MN_BUNDLE_ROOT", str(tmp_path))
    monkeypatch.setenv("MN_MOTIF_COMPONENTS", json.dumps({reference: relative}))

    monkeypatch.setattr(context, "source_manifest", lambda _: definition)
    monkeypatch.setattr(steps, "receive_input", lambda *_args, **_kwargs: SimpleNamespace(payload={}))
    monkeypatch.setattr(services, "current_job_id", lambda: "job")
    monkeypatch.setattr(service, "runtime_context_for_step", lambda **_: runtime)
    stop = threading.Event()
    monkeypatch.setattr(stop, "wait", lambda _timeout: stop.is_set())
    monkeypatch.setattr(supervisor, "ServiceContext", lambda **options: ServiceContext(stop_event=stop, **options))
    pages = []

    def observe(context, stop_event):
        if pages:
            stop_event.set()
            raise ValueError(private)
        return checked

    project = service.publish_cycle_report

    def read_report(context, snapshot):
        project(context, snapshot)
        page = (output / "web/index.html").read_bytes()
        for directory in (run, output):
            assert (directory / "web/index.html").read_bytes() == page
            handle = json.loads((directory / "web_ui.json").read_text())
            assert Path(handle["path"]) == directory / "web/index.html"
            assert handle["metadata"]["sha256"] == sha256(page).hexdigest()
        assert private not in page.decode()
        pages.append(page.decode())

    runtime["config"]["service"] = {"max_cycles": 2}
    monkeypatch.setattr(service, "publish_cycle_report", read_report)
    monkeypatch.setattr(cycle, "cycle", observe)
    service.run_service(SimpleNamespace(config={}))
    evidence = "A checked quotation" if role == "planner" else "Provider-accepted recipients"
    assert evidence in pages[0] and evidence not in pages[1]
    assert "cycle could not finish" in pages[1]
    status = (output / "marketing_status.json").read_text()
    assert json.loads(status)["status"] == "needs_review" and private not in status
