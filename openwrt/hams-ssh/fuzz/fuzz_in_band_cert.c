/* SPDX-License-Identifier: GPL-2.0-or-later
 * libFuzzer harness for the in-band certificate code of patches/003-certificate-in-band.patch. The code under test is copied unchanged out of the
 * patched Dropbear source by extract.sh (ident_readln, read_session_identification, hams_collect_peer_line, hams_put_own_cert, hams_check_peer);
 * only Dropbear's types are stubbed. First input byte picks the target:
 *   0: the peer's bytes before its version string, read through the real ident reader; checked against an independent model of the rules
 *   1: hams_put_own_cert with the input as the certificate file (output must fit the buffer send_session_identification allocates)
 *   2: hams_check_peer with a fuzzed name, algorithm and key blob (the checker is /bin/true; slow, so only 1 input in 32)
 * Build and run: run_fuzz.sh. */
#define _GNU_SOURCE
#include <errno.h>
#include <stdint.h>
#include <setjmp.h>
#include <signal.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/select.h>
#include <sys/wait.h>
#include <unistd.h>

#define HAMS_SSH_NONE 1
#define DROPBEAR_FUZZ 0
#define TRACE(x)
#define DEBUG1(x)
#define DROPBEAR_FD_ZERO(s) FD_ZERO(s)
#define IS_DROPBEAR_CLIENT 0
#define LOCAL_IDENT "SSH-2.0-dropbear_2025.89"

typedef struct { unsigned char *data; unsigned int len, size; } buffer;
static struct { int sock_in; char *remoteident; void (*remoteclosed)(void); } ses;
static jmp_buf bail;
static void checktimeouts(void) {}
static void *m_malloc(size_t n) { void *p = calloc(1, n ? n : 1); if (!p) abort(); return p; }
static void dropbear_exit(const char *fmt, ...) { (void)fmt; longjmp(bail, 1); }
static void remote_closed(void) { longjmp(bail, 2); }
static buffer *buf_new(unsigned int size) { buffer *b = m_malloc(sizeof *b); b->data = m_malloc(size); b->size = size; return b; }
static void buf_putbytes(buffer *b, const unsigned char *s, unsigned int n) {
	if (b->len + n > b->size) { fprintf(stderr, "BUFFER OVERFLOW: %u + %u > %u\n", b->len, n, b->size); abort(); }
	memcpy(b->data + b->len, s, n);
	b->len += n;
}
static void hams_collect_peer_line(const char *line, int len);

#include "extracted.inc"

static void reset(void) { hams_peer_len = 0; memset(hams_peer_pem, 0, sizeof hams_peer_pem); }

/* Independent model of what the peer chain must be: lines of at most 254 bytes (the reader cuts there), CR dropped, NUL-stripped at the end, at most
 * 100 lines, ended by a line that starts "SSH-"; whole chain at most HAMS_CERT_MAX with the newlines. Returns 1 if the model overflowed. */
static int model(const unsigned char *d, size_t n, char *out, int *outlen, int *found) {
	size_t i = 0;
	int lines = 0, over = 0;
	*outlen = 0; *found = 0;
	while (lines < 100 && i < n) {
		char line[256]; int pos = 0, nl = 0;
		while (pos < 255 && i < n) { unsigned char c = d[i++]; if (c == '\n') { nl = 1; break; } if (c != '\r') line[pos++] = c; }
		if (!nl && pos < 255) return over;        /* EOF in the middle of a line */
		lines++;
		if (pos >= 4 && memcmp(line, "SSH-", 4) == 0) { *found = 1; return over; }
		int len = pos;
		while (len > 0 && line[len - 1] == '\0') len--;
		if (len == 0 || len >= 255) continue;
		if (over || *outlen + len + 1 > HAMS_CERT_MAX) { over = 1; continue; }
		memcpy(out + *outlen, line, len); *outlen += len; out[(*outlen)++] = '\n';
	}
	return over;
}

int LLVMFuzzerTestOneInput(const uint8_t *data, size_t size) {
	static int count;
	if (size < 1) return 0;
	int mode = data[0] % 3;
	data++; size--;
	signal(SIGPIPE, SIG_IGN);
	if (mode == 0) {
		int p[2];
		if (size > 60000) return 0;
		/* A temp file, not a pipe: a pipe holds only 1-2 pages once the user is over fs.pipe-user-pages-soft (many parallel test runs), so a
		 * larger input blocks the write, libFuzzer's timer signal cuts it short and the harness aborts here. Reads see the same bytes then EOF. */
		FILE *tf = tmpfile();
		if (!tf) abort();
		p[0] = dup(fileno(tf)); p[1] = -1;
		if (p[0] < 0 || (size && fwrite(data, 1, size, tf) != size) || fflush(tf) != 0 || lseek(p[0], 0, SEEK_SET) != 0) abort();
		fclose(tf);
		reset();
		ses.sock_in = p[0]; ses.remoteident = NULL; ses.remoteclosed = remote_closed;
		int r = setjmp(bail);
		if (r == 0) read_session_identification();
		close(p[0]);
		free(ses.remoteident);
		static char want[HAMS_CERT_MAX]; int wlen, found;
		int over = model(data, size, want, &wlen, &found);
		if (hams_peer_len < 0 || hams_peer_len > HAMS_CERT_MAX) { fprintf(stderr, "peer length %d out of range\n", hams_peer_len); abort(); }
		if (over) {
#ifdef HAMS_PEER_OVER
			if (!hams_peer_over) { fprintf(stderr, "chain over the size limit is not marked\n"); abort(); }
#else
			if (hams_peer_len != wlen || memcmp(want, hams_peer_pem, wlen)) { fprintf(stderr, "oversize chain: collected bytes are not a clean prefix of the chain\n"); abort(); }
#endif
		} else if (hams_peer_len != wlen || memcmp(want, hams_peer_pem, wlen)) {
			fprintf(stderr, "collected chain differs from the model\n"); abort();
		}
	} else if (mode == 1) {
		int fd = memfd_create("cert", 0);
		if (fd < 0) abort();
		if (size && write(fd, data, size) != (ssize_t)size) abort();
		char name[64];
		snprintf(name, sizeof name, "/proc/self/fd/%d", fd);
		setenv("HAMS_SSH_CERT_FILE", name, 1);
		buffer *b = buf_new(strlen(LOCAL_IDENT "\r\n") + 1 + HAMS_CERT_MAX);
		hams_put_own_cert(b);
		buf_putbytes(b, (const unsigned char *)LOCAL_IDENT "\r\n", strlen(LOCAL_IDENT "\r\n"));
		close(fd); free(b->data); free(b);
	} else {
		if (size < 4 || (++count & 31) != 0) return 0;
		unsigned bloblen = (data[0] << 8 | data[1]) % 2200;
		size_t rest = size - 2;
		char name[300], algo[300];
		size_t nl = rest < 299 ? rest : 299;
		memcpy(name, data + 2, nl); name[nl] = 0;
		strcpy(algo, "ssh-ed25519");
		unsigned char *blob = m_malloc(bloblen + 1);
		for (unsigned i = 0; i < bloblen; i++) blob[i] = (unsigned char)(data[2 + i % rest] + i);
		setenv("HAMS_SSH_CERT_CHECK", "/bin/true", 1);
		reset();
		memcpy(hams_peer_pem, "x\n", 2); hams_peer_len = 2;
		int ok = hams_check_peer("server", name, (data[0] & 1) ? NULL : algo, (data[0] & 1) ? NULL : blob, (data[0] & 1) ? 0 : bloblen);
		if (!(data[0] & 1) && bloblen > 1024 && ok) { fprintf(stderr, "blob over 1024 accepted\n"); abort(); }
		free(blob);
	}
	return 0;
}
