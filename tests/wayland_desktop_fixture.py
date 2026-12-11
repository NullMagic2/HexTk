#!/usr/bin/env python3
"""Module: hex_toolkit.tests.wayland_desktop_fixture
Purpose: Independently inspect Wayland request ordering, FD pixels and lifetime refusals.
Created: 2026-12-10
Architecture: A disposable Unix socket implements a bounded test compositor, never a host display.
"""
import array,json,os,socket,struct,sys,time
from pathlib import Path
root=Path(sys.argv[1]);mode=sys.argv[2];path=root/'wayland-test';server=socket.socket(socket.AF_UNIX);server.bind(str(path));server.listen(1);print('ready',flush=True)
conn,_=server.accept();conn.settimeout(.01);pending=b'';fds=[];objects={1:'display'};globals={10:('wl_compositor',4),11:('wl_shm',1),12:('zwlr_layer_shell_v1',4),13:('wp_viewporter',1),14:('wp_fractional_scale_manager_v1',1),15:('zxdg_output_manager_v1',3),20:('wl_output',4)}
if mode!='absent':globals.update({30:('zwlr_foreign_toplevel_manager_v1',3),31:('ext_workspace_manager_v1',1)})
if mode=='missing-layer':del globals[12]
if mode=='integer':del globals[13]
W=lambda *v:struct.pack('='+len(v)*'I',*(x&0xffffffff for x in v))
def S(s):
 b=s.encode()+b'\0';return W(len(b))+b+b'\0'*((-len(b))%4)
def event(obj,op,body=b''):conn.sendall(W(obj,((8+len(body))<<16)|op)+body)
def text(b,at):
 n=struct.unpack_from('=I',b,at)[0];return b[at+4:at+4+n-1].decode(),at+4+(n+3)//4*4
top_manager=None;workspace_manager=None;old_top=None;old_workspace=None;epoch=0
TOP=4096 if mode=='client-id' else 0xff000001;GROUP=0xff000002;WORKSPACE=0xff000003
layers={};surface_layer={};attached={};pools={};buffers={};viewport={};fractional={};outs={};log=[];command='';serial=100

def configure(layer,width=640,height=320):
 global serial
 serial+=1;layers[layer]['serial']=serial;layers[layer]['acked']=False;event(layer,0,W(serial,width,height))

def output(obj,name):
 event(obj,0,W(0,0,300,200,0)+S('Test')+S('Panel')+W(0));event(obj,1,W(1,640,320,60000));event(obj,3,W(1));event(obj,4,S('TEST-1'));event(obj,5,S('Private compositor'));event(obj,2)

def announce_top(manager,identity=TOP):
 objects[identity]='zwlr_foreign_toplevel_handle_v1';event(manager,0,W(identity));event(identity,0,S('Native window'));event(identity,1,S('org.hex.Test'));event(identity,4,W(4,0))
def announce_workspaces(manager):
 objects[GROUP]='ext_workspace_group_handle_v1';objects[WORKSPACE]='ext_workspace_handle_v1'
 event(manager,0,W(GROUP));event(manager,1,W(WORKSPACE));event(GROUP,0,W(1));event(GROUP,3,W(WORKSPACE));event(WORKSPACE,0,S('persistent-workspace'));event(WORKSPACE,1,S('First'));event(WORKSPACE,2,W(8,0,0));event(WORKSPACE,3,W(1));event(WORKSPACE,4,W(15))
def done():
 if top_manager:event(TOP,5)
 if workspace_manager:event(workspace_manager,2)

try:
 while True:
  command_path=root/'command.json'
  if command_path.is_file():
   current=command_path.read_text()
   if current!=command:
    command=current;action=json.loads(command)
    if action['op']=='done':done()
    elif action['op']=='deny':event(WORKSPACE,4,W(0))
    elif action['op']=='updated':event(TOP,0,S('Updated title'));event(WORKSPACE,1,S('Updated workspace'))
    elif action['op']=='close-top':event(TOP,6)
    elif action['op']=='reuse-top':announce_top(top_manager);event(TOP,5)
    elif action['op']=='remove-workspace':event(GROUP,4,W(WORKSPACE));event(WORKSPACE,5);event(workspace_manager,2)
    elif action['op']=='replace-managers':
     registry=next(i for i,k in objects.items()if k=='registry');old_top=top_manager;old_workspace=workspace_manager
     event(registry,1,W(30));event(registry,1,W(31));globals[32]=('zwlr_foreign_toplevel_manager_v1',3);globals[33]=('ext_workspace_manager_v1',1)
     event(registry,0,W(32)+S('zwlr_foreign_toplevel_manager_v1')+W(3));event(registry,0,W(33)+S('ext_workspace_manager_v1')+W(1))
    elif action['op']=='late-finished':
     event(old_top,1);event(old_workspace,3)
    elif action['op']=='remove-managers':
     registry=next(i for i,k in objects.items()if k=='registry');event(registry,1,W(30));event(registry,1,W(31))
    elif action['op']=='scale':
     for obj in list(fractional):event(obj,0,W(action['scale']))
    elif action['op']=='configure':
     for layer in list(layers):configure(layer,action['width'],action['height'])
    elif action['op']=='remove':event(next(i for i,k in objects.items()if k=='registry'),1,W(20))
    elif action['op']=='add':
     event(next(i for i,k in objects.items()if k=='registry'),0,W(21)+S('wl_output')+W(4));globals[21]=('wl_output',4)
    elif action['op']=='close':
     for layer in list(layers):event(layer,1)
    elif action['op']=='disconnect':break
    elif action['op']=='malformed':conn.sendall(W(1,4<<16));break
  if command:(root/'command.ack').write_text(command)
  try:
   data,ancillary,flags,_=conn.recvmsg(65536,socket.CMSG_SPACE(16))
  except socket.timeout:continue
  if not data:break
  for level,kind,value in ancillary:
   if level==socket.SOL_SOCKET and kind==socket.SCM_RIGHTS:
    a=array.array('i');a.frombytes(value[:len(value)//a.itemsize*a.itemsize]);fds.extend(a)
  pending+=data
  while len(pending)>=8:
   obj,header=struct.unpack_from('=II',pending);n=header>>16;op=header&65535
   assert n>=8 and n%4==0
   if len(pending)<n:break
   body=pending[8:n];pending=pending[n:];v=struct.unpack('='+len(body)//4*'I',body);kind=objects.get(obj)
   log.append({'object':obj,'interface':kind,'opcode':op,'words':list(v)})
   if kind=='display' and op==1:
    objects[v[0]]='registry'
    for name,(interface,version)in globals.items():event(v[0],0,W(name)+S(interface)+W(version))
   elif kind=='display' and op==0:event(v[0],0,W(serial));event(1,1,W(v[0]))
   elif kind=='registry':
    name=v[0];interface,at=text(body,4);version,id=struct.unpack_from('=II',body,at);assert interface==globals[name][0] and version<=globals[name][1];objects[id]=interface
    if interface=='zwlr_foreign_toplevel_manager_v1':
     top_manager=id
     if name==30:announce_top(id)
    if interface=='ext_workspace_manager_v1':
     workspace_manager=id
     if name==31:announce_workspaces(id)
    if interface=='wl_shm':event(id,0,W(0));event(id,0,W(1))
    if interface=='wl_output':outs[id]=name;output(id,name)
   elif kind=='wl_compositor':objects[v[0]]='wl_surface'if op==0 else'wl_region'
   elif kind=='zxdg_output_manager_v1' and op==1:
    objects[v[0]]='zxdg_output_v1';event(v[0],0,W(-200,0));event(v[0],1,W(640,320));event(v[0],3,S('TEST-1'));event(v[1],2)
   elif kind=='zwlr_layer_shell_v1':
    assert op==0 and v[3]==0 and v[2]in outs
    objects[v[0]]='zwlr_layer_surface_v1';layers[v[0]]={'surface':v[1],'serial':0,'acked':False};surface_layer[v[1]]=v[0]
   elif kind=='wp_viewporter':objects[v[0]]='wp_viewport';viewport[v[0]]=v[1]
   elif kind=='wp_fractional_scale_manager_v1':objects[v[0]]='wp_fractional_scale_v1';fractional[v[0]]=v[1];event(v[0],0,W(120))
   elif kind=='zwlr_layer_surface_v1':
    if op==1:assert v[0]==15
    if op==4:assert v[0]==0
    if op==6:assert v[0]==layers[obj]['serial'];layers[obj]['acked']=True
    if op==7:layers.pop(obj,None)
   elif kind=='wl_shm':
    assert fds;objects[v[0]]='wl_shm_pool';pools[v[0]]=(fds.pop(0),v[1])
   elif kind=='wl_shm_pool':
    if op==0:
     assert v[5]==0 and v[4]==v[2]*4 and v[3]*v[4]<=pools[obj][1]
     objects[v[0]]='wl_buffer';buffers[v[0]]=(pools[obj][0],v[2],v[3])
   elif kind=='wl_surface':
    if op==1:
     layer=surface_layer[obj];assert layers[layer]['acked'],'buffer before configure ack';assert v[0]in buffers;attached[obj]=v[0]
    if op==6:
     layer=surface_layer[obj]
     if layers[layer]['serial']==0:assert obj not in attached;configure(layer)
     elif obj in attached:
      buffer=attached.pop(obj);fd,w,h=buffers[buffer];pixels=os.pread(fd,min(w*h*4,64),0);log.append({'commit':True,'width':w,'height':h,'prefix':pixels.hex()});event(buffer,0)
   (root/'trace.tmp').write_text(json.dumps(log));os.replace(root/'trace.tmp',root/'trace.json')
except (BrokenPipeError,ConnectionResetError):pass
finally:
 for fd in set(fds+[v[0]for v in pools.values()]):
  try:os.close(fd)
  except OSError:pass
 (root/'trace.tmp').write_text(json.dumps(log));os.replace(root/'trace.tmp',root/'trace.json');conn.close();server.close()
