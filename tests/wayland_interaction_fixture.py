#!/usr/bin/env python3
"""Module: hex_toolkit.tests.wayland_interaction_fixture
Purpose: Inspect real wire input grants, popup ordering and descriptor data transfers independently.
Created: 2026-12-11
Architecture: One disposable compositor socket sends native events and validates client requests;
command files control focus/ownership replacement without touching a host session.
"""
import array,json,os,socket,struct,sys,tempfile
from pathlib import Path

root=Path(sys.argv[1]);server=socket.socket(socket.AF_UNIX);server.bind(str(root/'wayland-test'));server.listen(1)
print('ready',flush=True)
conn,_=server.accept();conn.settimeout(.01)
W=lambda *v:struct.pack('='+len(v)*'I',*(x&0xffffffff for x in v))
def S(value):
    b=value.encode()+b'\0';return W(len(b))+b+b'\0'*((-len(b))%4)
def text(b,at=0):
    n=struct.unpack_from('=I',b,at)[0];return b[at+4:at+3+n].decode(),at+4+(n+3)//4*4
def event(obj,op,body=b'',fd=None):
    packet=W(obj,((8+len(body))<<16)|op)+body
    if fd is None:conn.sendall(packet)
    else:
        n=conn.sendmsg([packet],[(socket.SOL_SOCKET,socket.SCM_RIGHTS,array.array('i',[fd]))]);conn.sendall(packet[n:])
globals={10:('wl_compositor',4),11:('wl_shm',1),12:('zwlr_layer_shell_v1',4),20:('wl_output',4),30:('xdg_wm_base',1),31:('wl_seat',5),32:('wl_seat',5),33:('wl_data_device_manager',3)}
objects={1:'display'};pending=b'';fds=[];layers={};surface_layer={};xdgs={};popup_for={};popups={};positions={};pointers={};keyboards={};devices={};offers={};sources={};log=[];serial=100;command='';next_offer=0xff000000;owned_files=[];writes=[];reads=[];seat_objects={};old_pointers={};old_keyboards={};old_devices={};flushing=False
def keymap():
    data=b'xkb_keymap { xkb_keycodes { <ESC> = 9; <AC01> = 38; <UP> = 111; }; xkb_symbols { key <ESC> { [ Escape ] }; key <AC01> { [ a, A ] }; key <UP> { [ Up ] }; }; };\0'
    f=tempfile.TemporaryFile();f.write(data);f.flush();owned_files.append(f);return f.fileno(),len(data)
def input_event(action):
    global serial
    serial+=1;seat=action.get('seat',31);surface=action.get('surface',next(iter(surface_layer),0));pointer=pointers.get(seat);keyboard=keyboards.get(seat)
    if action['op']=='press':
        event(pointer,0,W(serial,surface,12*256,18*256));event(pointer,3,W(serial,1,action.get('button',273),1));event(pointer,5)
    elif action['op']=='release':event(pointer,3,W(serial,1,action.get('button',273),0));event(pointer,5)
    elif action['op']=='leave':event(pointer,1,W(serial,surface));event(pointer,5)
    elif action['op']=='key':
        event(keyboard,1,W(serial,surface,0));event(keyboard,4,W(serial,action.get('mods',0),0,0,0));event(keyboard,3,W(serial,1,action.get('key',1),1))
    elif action['op']=='focus-out':event(keyboard,2,W(serial,surface))
    elif action['op']=='focus-in':event(keyboard,1,W(serial,surface,0))
def selection(action,drag=False):
    global next_offer,serial
    seat=action.get('seat',31);device=devices[seat];next_offer+=1;offer=action.get('offer',next_offer);objects[offer]='wl_data_offer';offers[offer]=action.get('bytes','copy\nfile:///tmp/native-item\n').encode();event(device,0,W(offer));event(offer,0,S('x-special/gnome-copied-files'));event(offer,0,S('text/uri-list'))
    if drag:
        event(offer,1,W(3));serial+=1;event(device,1,W(serial,action['surface'],0,0,offer));event(offer,2,W(action.get('action',1)))
    else:
        event(device,5,W(offer));surface=action.get('surface',next(iter(surface_layer),0))
        if surface:event(keyboards[seat],1,W(serial,surface,0))
try:
    while True:
        path=root/'command.json'
        if path.is_file():
            current=path.read_text()
            if current!=command:
                command=current;action=json.loads(current);op=action['op']
                if op in ('press','release','leave','key','focus-out','focus-in'):input_event(action)
                elif op=='capabilities':event(seat_objects[action.get('seat',31)],0,W(action['caps']))
                elif op=='late-proxies':
                    seat=action.get('seat',31);surface=action['surface'];serial+=1
                    pointer=old_pointers[seat];event(pointer,0,W(serial,surface,0,0));event(pointer,3,W(serial,1,273,1));fd,n=keymap();event(old_keyboards[seat],0,W(1,n),fd)
                elif op=='late-keymap':
                    seat=action.get('seat',32);fd,n=keymap();event(old_keyboards.get(seat,keyboards[seat]),0,W(1,n),fd)
                elif op=='foreign-selection':event(devices[action.get('seat',32)],5,W(action['offer']))
                elif op=='manager-add':
                    globals[34]=('wl_data_device_manager',3);event(2,0,W(34)+S('wl_data_device_manager')+W(3))
                elif op=='late-device':
                    seat=action.get('seat',31);next_offer+=1;offer=next_offer;objects[offer]='wl_data_offer';offers[offer]=b'stale';event(old_devices[seat],0,W(offer));event(offer,0,S('text/uri-list'));event(old_devices[seat],5,W(offer))
                elif op=='selection':selection(action)
                elif op=='drag':selection(action,True)
                elif op=='drop':event(devices[action.get('seat',31)],4)
                elif op=='drag-leave':event(devices[action.get('seat',31)],2)
                elif op=='clear':event(devices[action.get('seat',31)],5,W(0))
                elif op=='remove':event(2,1,W(action['global']))
                elif op=='dismiss':event(popup_for[action['surface']],1)
                elif op=='late-configure':event(next(x for x,s in xdgs.items() if s==action['surface']),0,W(777))
                elif op=='source-send':
                    source=action['source'];reader,writer=socket.socketpair();reader.setblocking(False);event(source,1,S(action.get('mime','text/uri-list')),writer.fileno());writer.close();reads.append((source,reader,bytearray()))
                elif op=='source-cancel':event(action['source'],2)
                elif op=='flush':flushing=True
        if command:(root/'command.ack').write_text(command)
        if flushing:
            for fd,payload in writes[:]:
                try:
                    sent=os.write(fd,payload[:8192]);remaining=payload[sent:];writes.remove((fd,payload))
                    if remaining:writes.append((fd,remaining))
                    else:os.close(fd)
                except BlockingIOError:pass
                except (BrokenPipeError,ConnectionResetError):writes.remove((fd,payload));os.close(fd)
        for source,reader,data in reads[:]:
            try:
                b=reader.recv(8192)
                if b:data.extend(b)
                else:reader.close();reads.remove((source,reader,data));log.append({'sent':source,'bytes':data.decode()});(root/'trace.tmp').write_text(json.dumps(log));os.replace(root/'trace.tmp',root/'trace.json')
            except BlockingIOError:pass
        try:data,ancillary,flags,_=conn.recvmsg(65536,socket.CMSG_SPACE(128))
        except socket.timeout:continue
        if not data:break
        for level,kind,value in ancillary:
            if level==socket.SOL_SOCKET and kind==socket.SCM_RIGHTS:
                rights=array.array('i');rights.frombytes(value[:len(value)//rights.itemsize*rights.itemsize]);fds.extend(rights)
        pending+=data
        while len(pending)>=8:
            obj,h=struct.unpack_from('=II',pending);size=h>>16;op=h&65535;assert size>=8 and size%4==0
            if len(pending)<size:break
            b=pending[8:size];pending=pending[size:];v=struct.unpack('='+len(b)//4*'I',b);kind=objects.get(obj);log.append({'object':obj,'interface':kind,'opcode':op,'words':list(v)})
            if kind=='display' and op==1:
                objects[v[0]]='registry'
                for name,(interface,version)in globals.items():event(v[0],0,W(name)+S(interface)+W(version))
            elif kind=='display' and op==0:event(v[0],0,W(serial));event(1,1,W(v[0]))
            elif kind=='registry':
                name=v[0];interface,at=text(b,4);version,id=struct.unpack_from('=II',b,at);objects[id]=interface
                if interface=='wl_shm':event(id,0,W(0))
                elif interface=='wl_seat':event(id,0,W(3));event(id,1,S('SEAT-'+str(name)));positions[id]=name;seat_objects[name]=id
                elif interface=='wl_output':event(id,0,W(0,0,300,200,0)+S('Test')+S('Panel')+W(0));event(id,1,W(1,640,320,60000));event(id,3,W(1));event(id,4,S('NATIVE'));event(id,2)
            elif kind=='wl_compositor':objects[v[0]]='wl_surface'if op==0 else'wl_region'
            elif kind=='wl_seat':
                if op==0:
                    seat=positions[obj]
                    if seat in pointers:old_pointers[seat]=pointers[seat]
                    objects[v[0]]='wl_pointer';pointers[seat]=v[0]
                elif op==1:
                    seat=positions[obj]
                    if seat in keyboards:old_keyboards[seat]=keyboards[seat]
                    objects[v[0]]='wl_keyboard';keyboards[seat]=v[0];fd,n=keymap();event(v[0],0,W(1,n),fd);event(v[0],5,W(25,600))
            elif kind=='wl_pointer' and op==1:
                for seat,current in pointers.items():
                    if current==obj:old_pointers[seat]=obj
            elif kind=='wl_keyboard' and op==0:
                for seat,current in keyboards.items():
                    if current==obj:old_keyboards[seat]=obj
            elif kind=='wl_data_device' and op==2:
                for seat,current in devices.items():
                    if current==obj:old_devices[seat]=obj
            elif kind=='zwlr_layer_shell_v1':objects[v[0]]='layer';layers[v[0]]={'surface':v[1],'serial':0};surface_layer[v[1]]=v[0]
            elif kind=='layer' and op==5:assert v[0]in popups;popups[v[0]]['attached']=True
            elif kind=='xdg_wm_base':
                if op==1:objects[v[0]]='positioner'
                elif op==2:objects[v[0]]='xdg_surface';xdgs[v[0]]=v[1]
            elif kind=='xdg_surface':
                if op==2:objects[v[0]]='popup';popup_for[xdgs[obj]]=v[0];popups[v[0]]={'xdg':obj,'parent':v[1],'positioner':v[2],'grab':False,'attached':v[1]!=0}
            elif kind=='popup':
                if op==1:assert popups[obj]['attached'];popups[obj]['grab']=True
                elif op==0:
                    child=[p for p in popups if popups[p]['parent']==popups[obj]['xdg']];assert not child,'parent popup destroyed before submenu';popups.pop(obj)
            elif kind=='wl_surface' and op==6:
                if obj in surface_layer:
                    layer=surface_layer[obj]
                    if layers[layer]['serial']==0:serial+=1;layers[layer]['serial']=serial;event(layer,0,W(serial,640,320))
                elif obj in popup_for:
                    role=popup_for[obj];p=popups.get(role)
                    if p and not p.get('configured'):
                        assert p['grab'];p['configured']=True;serial+=1;event(role,0,W(600,290,180,96));event(p['xdg'],0,W(serial))
            elif kind=='wl_data_device_manager':
                if op==0:objects[v[0]]='wl_data_source';sources[v[0]]=[]
                elif op==1:
                    seat=positions[v[1]]
                    if seat in devices:old_devices[seat]=devices[seat]
                    objects[v[0]]='wl_data_device';devices[seat]=v[0]
            elif kind=='wl_data_source':
                if op==0:sources[obj].append(text(b)[0])
            elif kind=='wl_data_offer':
                if op==1:
                    assert fds;fd=fds.pop(0);mime,_=text(b);assert mime in ('text/uri-list','x-special/gnome-copied-files');
                    os.set_blocking(fd,False);writes.append((fd,offers[obj]))
                elif op==2:offers.pop(obj,None);objects.pop(obj,None)
                elif op==3:log.append({'finished':obj})
            (root/'trace.tmp').write_text(json.dumps(log));os.replace(root/'trace.tmp',root/'trace.json')
except (BrokenPipeError,ConnectionResetError):pass
finally:
    for fd in fds+[fd for fd,_ in writes]:
        try:os.close(fd)
        except OSError:pass
    for _,stream,_ in reads:stream.close()
    for f in owned_files:f.close()
    conn.close();server.close()
