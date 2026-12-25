#!/usr/bin/env python3
"""WittyMediaPlayer's changes to FFmpeg's sources, applied to a fresh copy before it is configured: patch-ffmpeg.py <dir>.

MediaCodec (LGPL-2.1-or-later, as FFmpeg): a decoder that takes no more input and gives no picture was asked again
forever, inside one call, so the player could never leave it. After a second and a half of that the call fails with
ETIMEDOUT.

Vulkan video (LGPL-2.1-or-later): the range of slice data handed to the driver is padded to its alignment, and the
padding kept bytes of an earlier picture, which NVIDIA's driver reads (pictures of several slices came out damaged).
"""
import sys

CHANGES = {
    "libavcodec/vulkan_decode.c": [
        (
            "                               ctx->caps.minBitstreamBufferSizeAlignment);\n",
            "                               ctx->caps.minBitstreamBufferSizeAlignment);\n"
            "\n"
            "    /* The range handed to the driver is padded to the alignment: leave no\n"
            "     * bytes of an earlier picture there. */\n"
            "    memset(((FFVkBuffer *)vp->slices_buf)->mapped_mem + vp->slices_size, 0,\n"
            "           data_size - vp->slices_size);\n",
        ),
    ],
    "libavcodec/mediacodecdec.c": [
        ('#include "libavutil/pixfmt.h"\n', '#include "libavutil/pixfmt.h"\n#include "libavutil/time.h"\n'),
        (
            "    /* feed decoder */\n    while (1) {\n",
            "    /* feed decoder */\n    int64_t stuck_since = 0;\n    int stuck = 0;\n    while (1) {\n",
        ),
        (
            "                    ret == AVERROR(EAGAIN))\n                    continue;\n",
            "                    ret == AVERROR(EAGAIN)) {\n"
            "                    /* The count as well as the time: a process put to sleep for a while is not a stuck codec. */\n"
            "                    if (!stuck++) {\n"
            "                        stuck_since = av_gettime_relative();\n"
            "                    } else if (stuck > 100 && av_gettime_relative() - stuck_since > 1500000) {\n"
            '                        av_log(avctx, AV_LOG_ERROR, "The decoder takes no input and gives no output\\n");\n'
            "                        return AVERROR(ETIMEDOUT);\n"
            "                    }\n"
            "                    /* With no picture yet the output is not waited for: don't spin. */\n"
            "                    av_usleep(2000);\n"
            "                    continue;\n"
            "                }\n",
        ),
        (
            "            s->ctx->current_input_buffer = index;\n",
            "            s->ctx->current_input_buffer = index;\n            stuck = 0;\n",
        ),
    ],
}

for name, changes in CHANGES.items():
    path = f"{sys.argv[1]}/{name}"
    with open(path, encoding="utf-8") as f:
        text = f.read()
    for old, new in changes:
        if text.count(old) != 1:
            sys.exit(f"patch-ffmpeg.py: {name} is not what the change was written for: {old!r}")
        text = text.replace(old, new)
    with open(path, "w", encoding="utf-8") as f:
        f.write(text)
