import socket, subprocess, threading, time, os, sys
def listener(port):
    s=socket.socket(); s.setsockopt(socket.SOL_SOCKET,socket.SO_REUSEADDR,1); s.bind(("127.0.0.1",port)); s.listen(1); return s
out={}
# client hello from real openssl
s=listener(18443)
p=subprocess.Popen(["openssl","s_client","-connect","127.0.0.1:18443","-tls1_3"],stdin=subprocess.DEVNULL,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
c,_=s.accept(); time.sleep(0.3); out["client_hello_openssl"]=c.recv(65536); c.close(); p.wait(); s.close()
# server hello via relay
subprocess.run("openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -keyout k.pem -out c.pem -subj /CN=t -days 2",shell=True,capture_output=True)
srv=subprocess.Popen(["openssl","s_server","-accept","18444","-key","k.pem","-cert","c.pem","-tls1_3","-quiet"],stdin=subprocess.PIPE,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
time.sleep(1)
s=listener(18445)
cl=subprocess.Popen(["openssl","s_client","-connect","127.0.0.1:18445","-tls1_3"],stdin=subprocess.PIPE,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
a,_=s.accept(); b=socket.create_connection(("127.0.0.1",18444))
a.settimeout(2); b.settimeout(2)
a_data=a.recv(65536); b.sendall(a_data)
time.sleep(0.5); out["server_hello_openssl"]=b.recv(65536)
cl.kill(); srv.kill(); a.close(); b.close()
# ssh client kexinit
s=listener(18446)
p=subprocess.Popen(["ssh","-o","BatchMode=yes","-o","StrictHostKeyChecking=no","-p","18446","-i","/dev/null","x@127.0.0.1"],stdin=subprocess.DEVNULL,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
c,_=s.accept(); c.sendall(b"SSH-2.0-test\r\n"); time.sleep(0.5); out["ssh_client"]=c.recv(65536); c.close(); p.kill()
for k,v in out.items():
    open(k+".hex","w").write(v.hex()+"\n"); print(k,len(v))
