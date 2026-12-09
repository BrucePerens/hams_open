# SPDX-License-Identifier: GPL-2.0-or-later
"""A throwaway certificate authority for the hams-ssh tests (never the real hams.com CA): a root, an operating CA below it, member and node certificates
with the hams.com callsign attribute and policies, and a CRL. Everything is the `openssl` command line, as in the script under test."""

import datetime
import pathlib
import subprocess

CALLSIGN_OID = "1.3.6.1.4.1.66926.1.1"
POLICY_LICENSED = "1.3.6.1.4.1.66926.2.1"
POLICY_SWL = "1.3.6.1.4.1.66926.2.3"
POLICY_HUB = "1.3.6.1.4.1.66926.2.5"
HUB_CALLSIGN_OID = "1.3.6.1.4.1.66926.1.7"
STAMP = "%Y%m%d%H%M%SZ"


def openssl(*args, cwd=None):
    return subprocess.run(["openssl", *args], check=True, capture_output=True, text=True, cwd=cwd).stdout


class ThrowawayCA:
    """Root plus operating CA in `directory`; `anchors` is the root PEM, `intermediates` the operating CA PEM."""

    def __init__(self, directory, name="Throwaway"):
        self.dir = pathlib.Path(directory)
        self.dir.mkdir(parents=True, exist_ok=True)
        self.anchors = self.dir / "root.pem"
        self.intermediates = self.dir / "operating.pem"
        self.serial = 0
        openssl("ecparam", "-name", "prime256v1", "-genkey", "-noout", "-out", str(self.dir / "root.key"))
        openssl("req", "-x509", "-new", "-key", str(self.dir / "root.key"), "-subj", f"/CN={name} Root", "-days", "30", "-out", str(self.anchors),
                "-addext", "basicConstraints=critical,CA:TRUE", "-addext", "keyUsage=keyCertSign,cRLSign")
        (self.dir / "index.txt").write_text("")
        (self.dir / "crlnumber").write_text("01\n")
        (self.dir / "ca.cnf").write_text(
            "[ca]\ndefault_ca=op\n[op]\ndatabase=index.txt\nserial=serial.txt\ncrlnumber=crlnumber\nnew_certs_dir=.\n"
            "default_md=sha256\ndefault_days=5\npolicy=any\nunique_subject=no\ncopy_extensions=none\n[any]\n[req]\ndistinguished_name=dn\nprompt=no\n[dn]\nCN=x\n"
        )
        self.op_key = self.dir / "operating.key"
        openssl("ecparam", "-name", "prime256v1", "-genkey", "-noout", "-out", str(self.op_key))
        csr = self.dir / "operating.csr"
        openssl("req", "-new", "-key", str(self.op_key), "-subj", f"/CN={name} Operating CA", "-out", str(csr))
        ext = self.dir / "operating.ext"
        ext.write_text("basicConstraints=critical,CA:TRUE,pathlen:0\nkeyUsage=keyCertSign,cRLSign\n")
        (self.dir / "serial.txt").write_text("1000\n")
        self._sign(csr, ext, self.intermediates, self.dir / "root.key", self.anchors, days=20)
        # the operating CA signs the leaf certificates and the CRL: its own database
        self.cadb = self.dir / "op"
        self.cadb.mkdir()
        (self.cadb / "index.txt").write_text("")
        (self.cadb / "serial.txt").write_text("2000\n")
        (self.cadb / "crlnumber").write_text("01\n")
        (self.cadb / "ca.cnf").write_text(
            "[ca]\ndefault_ca=op\n[op]\ndatabase=index.txt\nserial=serial.txt\ncrlnumber=crlnumber\nnew_certs_dir=.\n"
            f"certificate={self.intermediates}\nprivate_key={self.op_key}\ndefault_crl_days=7\ndefault_md=sha256\ndefault_days=5\npolicy=any\nunique_subject=no\n[any]\n"
        )

    def _sign(self, csr, ext, out, key, cert, days):
        (self.dir / "root.cnf").write_text(
            f"[ca]\ndefault_ca=op\n[op]\ndatabase=index.txt\nserial=serial.txt\nnew_certs_dir=.\ncertificate={cert}\nprivate_key={key}\n"
            "default_md=sha256\ndefault_days=20\npolicy=any\nunique_subject=no\n[any]\n"
        )
        openssl("ca", "-batch", "-notext", "-preserveDN", "-config", str(self.dir / "root.cnf"), "-in", str(csr), "-extfile", str(ext), "-days", str(days), "-out", str(out), cwd=self.dir)

    def issue(self, name, callsign="K6BP", policy=POLICY_LICENSED, eku="clientAuth", san=None, key_type="prime256v1", days=3, start=None, end=None, own_ca=None, hub=None):
        """Issues certificate `name`; returns (cert path, key path). callsign None: no callsign attribute. start/end are datetimes (UTC)."""
        key = self.dir / (name + ".key")
        csr = self.dir / (name + ".csr")
        cert = self.dir / (name + ".pem")
        openssl("ecparam", "-name", key_type, "-genkey", "-noout", "-out", str(key))
        cnf = ["oid_section=oids", "[oids]", f"callsign={CALLSIGN_OID}", "[req]", "distinguished_name=dn", "prompt=no", "[dn]"]
        if callsign:
            cnf.append(f"callsign={callsign}")
        cnf += [f"CN={name}", "[ext]", f"extendedKeyUsage={eku}", "keyUsage=digitalSignature"]
        if policy:
            cnf.append(f"certificatePolicies={policy}")
        if san:
            cnf.append("subjectAltName=" + san)
        if hub:
            cnf.append(f"{HUB_CALLSIGN_OID}=ASN1:UTF8String:{hub}")
        conf = self.dir / (name + ".cnf")
        conf.write_text("\n".join(cnf) + "\n")
        openssl("req", "-new", "-key", str(key), "-config", str(conf), "-out", str(csr))
        args = ["ca", "-batch", "-notext", "-config", str(self.cadb / "ca.cnf"), "-preserveDN", "-in", str(csr), "-extfile", str(conf), "-extensions", "ext", "-out", str(cert)]
        if start or end:
            args += ["-startdate", start.strftime(STAMP), "-enddate", end.strftime(STAMP)]
        else:
            args += ["-days", str(days)]
        openssl(*args, cwd=self.cadb)
        return cert, key

    def revoke(self, cert):
        openssl("ca", "-batch", "-config", str(self.cadb / "ca.cnf"), "-revoke", str(cert), cwd=self.cadb)

    def crl(self, name="crl.pem", next_update_in=None):
        """Writes the operating CA's CRL; next_update_in is a timedelta (negative: a CRL that is already stale)."""
        out = self.dir / name
        args = ["ca", "-batch", "-config", str(self.cadb / "ca.cnf"), "-gencrl", "-out", str(out)]
        if next_update_in is not None:
            now = datetime.datetime.now(datetime.timezone.utc)
            args += ["-crl_lastupdate", (now + next_update_in - datetime.timedelta(days=1)).strftime(STAMP), "-crl_nextupdate", (now + next_update_in).strftime(STAMP)]
        openssl(*args, cwd=self.cadb)
        return out

    def issue_under(self, name, hub_cert, hub_key, callsign, hub, serial, start=None, end=None, policy=POLICY_LICENSED, eku="clientAuth"):
        """A hub-issued router certificate (HAM-0026): signed by the hub certificate's key, not by any CA; carries the hub-callsign extension."""
        key = self.dir / (name + ".key")
        csr = self.dir / (name + ".csr")
        cert = self.dir / (name + ".pem")
        openssl("ecparam", "-name", "prime256v1", "-genkey", "-noout", "-out", str(key))
        conf = self.dir / (name + ".cnf")
        conf.write_text(
            "\n".join(["oid_section=oids", "[oids]", f"callsign={CALLSIGN_OID}", "[req]", "distinguished_name=dn", "prompt=no", "[dn]", f"callsign={callsign}", f"CN={name}",
                       "[ext]", f"extendedKeyUsage={eku}", "keyUsage=digitalSignature", f"certificatePolicies={policy}", f"{HUB_CALLSIGN_OID}=ASN1:UTF8String:{hub}"]) + "\n")
        openssl("req", "-new", "-key", str(key), "-config", str(conf), "-out", str(csr))
        now = datetime.datetime.now(datetime.timezone.utc)
        start = start or now - datetime.timedelta(hours=1)
        end = end or now + datetime.timedelta(days=90)
        days = (end - start).days + 1
        # `openssl x509 -req` has no start date before OpenSSL 3.4: set both dates with -not_before/-not_after when it knows them, else by days
        openssl("x509", "-req", "-in", str(csr), "-CA", str(hub_cert), "-CAkey", str(hub_key), "-set_serial", str(serial), "-extfile", str(conf), "-extensions", "ext",
                "-not_before", start.strftime(STAMP), "-not_after", end.strftime(STAMP), "-out", str(cert))
        return cert, key
