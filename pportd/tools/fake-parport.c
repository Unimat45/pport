/*
 * fake-parport: a userspace /dev/parport0 that answers the ppdev ioctls
 * pportd uses, for testing on machines without a parallel port (WSL, VMs).
 *
 * Build (Fedora: dnf install gcc fuse3-devel):
 *     gcc -O2 -Wall -o fake-parport fake-parport.c $(pkg-config --cflags --libs fuse3)
 *
 * Run (needs root for /dev/cuse; -f stays in the foreground and logs writes):
 *     sudo modprobe cuse
 *     sudo ./fake-parport -f [--name=parport0]
 *     sudo chgrp lp /dev/parport0 && sudo chmod 660 /dev/parport0
 *
 * Every PPWDATA is printed as "write 0b........" on stdout, and the current
 * value is kept in /run/fake-<name>.value (one line, decimal) for scripts.
 *
 * Behaviour copied from drivers/char/ppdev.c: data ioctls need PPCLAIM
 * first (EINVAL otherwise), claiming twice on the same open file is EINVAL,
 * PPRELEASE without a claim is EINVAL, closing the file releases the claim.
 * One difference: the real PPCLAIM waits while another process holds the
 * port; this one fails with EBUSY.
 */

#define FUSE_USE_VERSION 31

#include <cuse_lowlevel.h>
#include <fuse_opt.h>

#include <errno.h>
#include <linux/ppdev.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>

static unsigned char data_reg;
static uint64_t owner; /* fh of the claiming open file, 0 = nobody */
static uint64_t next_fh = 1;
static char value_path[256];

static void print_bits(const char *what, unsigned char v)
{
    char bits[9];
    for (int i = 0; i < 8; i++)
        bits[i] = (v & (0x80 >> i)) ? '1' : '0';
    bits[8] = 0;
    printf("%s 0b%s\n", what, bits);
    fflush(stdout);
}

static void save_value(void)
{
    FILE *f = fopen(value_path, "w");
    if (f) {
        fprintf(f, "%u\n", data_reg);
        fclose(f);
    }
}

static void fp_open(fuse_req_t req, struct fuse_file_info *fi)
{
    fi->fh = next_fh++;
    fi->direct_io = 1;
    fuse_reply_open(req, fi);
}

static void fp_release(fuse_req_t req, struct fuse_file_info *fi)
{
    if (owner == fi->fh) {
        owner = 0;
        printf("released (file closed)\n");
        fflush(stdout);
    }
    fuse_reply_err(req, 0);
}

static void fp_ioctl(fuse_req_t req, int cmd, void *arg,
                     struct fuse_file_info *fi, unsigned flags,
                     const void *in_buf, size_t in_bufsz, size_t out_bufsz)
{
    (void)arg;
    (void)flags;
    (void)out_bufsz;

    switch ((unsigned int)cmd) {
    case PPCLAIM:
        if (owner == fi->fh) {
            fuse_reply_err(req, EINVAL);
        } else if (owner != 0) {
            fuse_reply_err(req, EBUSY);
        } else {
            owner = fi->fh;
            printf("claimed\n");
            fflush(stdout);
            fuse_reply_ioctl(req, 0, NULL, 0);
        }
        return;
    case PPRELEASE:
        if (owner != fi->fh) {
            fuse_reply_err(req, EINVAL);
        } else {
            owner = 0;
            printf("released\n");
            fflush(stdout);
            fuse_reply_ioctl(req, 0, NULL, 0);
        }
        return;
    case PPWDATA:
        if (owner != fi->fh || in_bufsz < 1) {
            fuse_reply_err(req, EINVAL);
            return;
        }
        data_reg = *(const unsigned char *)in_buf;
        print_bits("write", data_reg);
        save_value();
        fuse_reply_ioctl(req, 0, NULL, 0);
        return;
    case PPRDATA:
        if (owner != fi->fh) {
            fuse_reply_err(req, EINVAL);
            return;
        }
        fuse_reply_ioctl(req, 0, &data_reg, 1);
        return;
    default:
        fuse_reply_err(req, ENOTTY);
    }
}

static const struct cuse_lowlevel_ops ops = {
    .open = fp_open,
    .release = fp_release,
    .ioctl = fp_ioctl,
};

struct options {
    char *name;
};

static const struct fuse_opt opt_spec[] = {
    {"--name=%s", offsetof(struct options, name), 0},
    FUSE_OPT_END,
};

int main(int argc, char **argv)
{
    struct fuse_args args = FUSE_ARGS_INIT(argc, argv);
    struct options opts = {0};

    if (fuse_opt_parse(&args, &opts, opt_spec, NULL) != 0)
        return 1;
    const char *name = opts.name ? opts.name : "parport0";

    char dev_name[128];
    snprintf(dev_name, sizeof(dev_name), "DEVNAME=%s", name);
    snprintf(value_path, sizeof(value_path), "/run/fake-%s.value", name);
    save_value();

    const char *dev_info_argv[] = {dev_name};
    struct cuse_info ci = {
        .dev_info_argc = 1,
        .dev_info_argv = dev_info_argv,
        .flags = 0, /* restricted ioctls: the kernel copies data by _IOC size */
    };

    printf("fake /dev/%s ready\n", name);
    fflush(stdout);
    /* Single-threaded (-s) so the globals need no locking. */
    fuse_opt_add_arg(&args, "-s");
    return cuse_lowlevel_main(args.argc, args.argv, &ci, &ops, NULL);
}
