// 쎈스컬 영상 디코더: libavformat/libavcodec 를 직접 써서
// 파일을 열어 둔 채로 탐색한다(프레임마다 프로그램을 띄우지 않음).
//
// Rust 쪽에는 아주 작은 C API 만 노출한다(src/libav.rs).
//   sc_open   : 파일 열기 + 정보 (threads = 디코딩 스레드 수)
//   sc_frame  : t 초의 프레임을 out_w x out_h RGB24 로
//   sc_close
//
// 탐색 전략
//   - 키프레임 모드(드래그·빠른 셔틀): t 직전 키프레임으로 seek → 키프레임 패킷 하나만 디코딩.
//     디코더 스레드 파이프라인이 다음 프레임을 기다리지 않도록 바로 drain 한다.
//   - 정확 모드(멈춤·프레임 이동·재생): 직전에 디코딩한 위치 바로 뒤(1.5초 이내)면
//     seek 없이 이어서 디코딩하고, 아니면 키프레임으로 seek 후 목표까지 디코딩.

#include <libavcodec/avcodec.h>
#include <libavformat/avformat.h>
#include <libavutil/avutil.h>
#include <libavutil/imgutils.h>
#include <libavutil/pixdesc.h>
#include <libswscale/swscale.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

typedef struct ScInfo {
    double duration;
    double fps;
    int32_t width;
    int32_t height;
    int64_t bit_rate;
    char codec[32];
    char profile[64];
    char pix_fmt[32];
    char creation_time[64];
    int32_t has_audio;
} ScInfo;

typedef struct ScDec {
    AVFormatContext *fmt;
    AVCodecContext *cc;
    AVStream *st;
    int si;
    AVPacket *pkt;
    AVFrame *frame;
    struct SwsContext *sws;
    int64_t start;      // 스트림 시작 pts
    int64_t frame_dur;  // 스트림 시간 단위의 한 프레임 길이
    int64_t last_pts;   // 마지막으로 돌려준 프레임 pts (없으면 AV_NOPTS_VALUE)
    int last_exact;     // 마지막 디코딩이 정확 모드였는지
    int last_flags;     // 마지막 건너뛰기 방식(SC_FAST|SC_NONREF)
    int eof;            // 디코더를 끝까지 비웠는지(다음엔 seek 필요)
} ScDec;

static void set_err(char *err, int len, const char *what, int code) {
    if (!err || len <= 0) return;
    char buf[AV_ERROR_MAX_STRING_SIZE] = {0};
    if (code) av_strerror(code, buf, sizeof buf);
    snprintf(err, (size_t)len, "%s%s%s", what, code ? ": " : "", buf);
}

static void copy_str(char *dst, size_t n, const char *src) {
    if (!src) src = "";
    snprintf(dst, n, "%s", src);
}

void sc_close(ScDec *d) {
    if (!d) return;
    sws_freeContext(d->sws);
    av_frame_free(&d->frame);
    av_packet_free(&d->pkt);
    avcodec_free_context(&d->cc);
    avformat_close_input(&d->fmt);
    av_free(d);
}

ScDec *sc_open(const char *path, int threads, ScInfo *info, char *err, int errlen) {
    av_log_set_level(AV_LOG_QUIET);
    ScDec *d = av_mallocz(sizeof *d);
    if (!d) return NULL;
    int r = avformat_open_input(&d->fmt, path, NULL, NULL);
    if (r < 0) { set_err(err, errlen, "열 수 없음", r); av_free(d); return NULL; }
    if ((r = avformat_find_stream_info(d->fmt, NULL)) < 0) { set_err(err, errlen, "스트림 정보 없음", r); goto fail; }
    const AVCodec *codec = NULL;
    d->si = av_find_best_stream(d->fmt, AVMEDIA_TYPE_VIDEO, -1, -1, &codec, 0);
    if (d->si < 0 || !codec) { set_err(err, errlen, "영상 스트림 또는 디코더 없음", d->si < 0 ? d->si : 0); goto fail; }
    d->st = d->fmt->streams[d->si];
    for (unsigned i = 0; i < d->fmt->nb_streams; i++)
        if ((int)i != d->si) d->fmt->streams[i]->discard = AVDISCARD_ALL;  // 오디오 등은 읽지 않음

    d->cc = avcodec_alloc_context3(codec);
    if (!d->cc) goto fail;
    avcodec_parameters_to_context(d->cc, d->st->codecpar);
    d->cc->thread_count = threads;  // 0 = CPU 코어 수만큼. 스레드마다 4K 프레임 버퍼를 잡으므로 적당히 제한
    d->cc->thread_type = FF_THREAD_FRAME | FF_THREAD_SLICE;
    d->cc->pkt_timebase = d->st->time_base;
    if ((r = avcodec_open2(d->cc, codec, NULL)) < 0) { set_err(err, errlen, "디코더 열기 실패", r); goto fail; }

    d->pkt = av_packet_alloc();
    d->frame = av_frame_alloc();
    d->start = d->st->start_time != AV_NOPTS_VALUE ? d->st->start_time : 0;
    d->last_pts = AV_NOPTS_VALUE;
    d->eof = 1;  // 처음엔 무조건 seek

    AVRational fr = av_guess_frame_rate(d->fmt, d->st, NULL);
    double fps = (fr.num > 0 && fr.den > 0) ? av_q2d(fr) : 0.0;
    d->frame_dur = fps > 0 ? av_rescale_q(1, av_inv_q(fr), d->st->time_base) : 1;
    if (d->frame_dur < 1) d->frame_dur = 1;

    if (info) {
        memset(info, 0, sizeof *info);
        double dur = 0;
        if (d->st->duration != AV_NOPTS_VALUE) dur = d->st->duration * av_q2d(d->st->time_base);
        else if (d->fmt->duration != AV_NOPTS_VALUE) dur = d->fmt->duration / (double)AV_TIME_BASE;
        info->duration = dur;
        info->fps = fps;
        info->width = d->st->codecpar->width;
        info->height = d->st->codecpar->height;
        info->bit_rate = d->fmt->bit_rate;
        copy_str(info->codec, sizeof info->codec, avcodec_get_name(d->st->codecpar->codec_id));
        copy_str(info->profile, sizeof info->profile, avcodec_profile_name(d->st->codecpar->codec_id, d->st->codecpar->profile));
        copy_str(info->pix_fmt, sizeof info->pix_fmt, av_get_pix_fmt_name((enum AVPixelFormat)d->st->codecpar->format));
        const AVDictionaryEntry *e = av_dict_get(d->fmt->metadata, "creation_time", NULL, 0);
        if (!e) e = av_dict_get(d->st->metadata, "creation_time", NULL, 0);
        copy_str(info->creation_time, sizeof info->creation_time, e ? e->value : NULL);
        info->has_audio = av_find_best_stream(d->fmt, AVMEDIA_TYPE_AUDIO, -1, -1, NULL, 0) >= 0;
    }
    return d;
fail:
    sc_close(d);
    return NULL;
}

static int64_t frame_pts(const AVFrame *f) {
    return f->best_effort_timestamp != AV_NOPTS_VALUE ? f->best_effort_timestamp : f->pts;
}

static int to_rgb(ScDec *d, const AVFrame *f, int w, int h, uint8_t *rgb) {
    d->sws = sws_getCachedContext(d->sws, f->width, f->height, (enum AVPixelFormat)f->format, w, h, AV_PIX_FMT_RGB24,
                                  SWS_FAST_BILINEAR, NULL, NULL, NULL);
    if (!d->sws) return -1;
    uint8_t *dst[4] = {rgb, NULL, NULL, NULL};
    int ls[4] = {w * 3, 0, 0, 0};
    sws_scale(d->sws, (const uint8_t *const *)f->data, f->linesize, 0, f->height, dst, ls);
    return 0;
}

// flags: SC_KEY = 키프레임만, SC_FAST = 디블로킹(루프 필터) 생략, SC_NONREF = 참조 안 되는 프레임(B) 건너뜀
#define SC_KEY 1
#define SC_FAST 2
#define SC_NONREF 4

static void set_skips(ScDec *d, int flags) {
    d->cc->skip_loop_filter = (flags & SC_FAST) ? AVDISCARD_ALL : AVDISCARD_DEFAULT;
    d->cc->skip_frame = (flags & SC_KEY) ? AVDISCARD_NONKEY : (flags & SC_NONREF) ? AVDISCARD_NONREF : AVDISCARD_DEFAULT;
}

static int do_seek(ScDec *d, int64_t target, int keyframe_only) {
    int r = av_seek_frame(d->fmt, d->si, target, AVSEEK_FLAG_BACKWARD);
    if (r < 0) r = av_seek_frame(d->fmt, d->si, target, AVSEEK_FLAG_BACKWARD | AVSEEK_FLAG_ANY);
    avcodec_flush_buffers(d->cc);
    d->eof = 0;
    d->last_pts = AV_NOPTS_VALUE;
    return r;
}

// 반환: 0 성공, <0 실패. got_t 에 실제로 보여 주는 프레임의 시각(초).
int sc_frame(ScDec *d, double t, int flags, int out_w, int out_h, uint8_t *rgb, double *got_t, char *err, int errlen) {
    if (!d) return -1;
    int keyframe_only = flags & SC_KEY;
    // 건너뛰기 방식이 바뀌면 이어서 디코딩하지 않는다(참조 프레임이 빠졌을 수 있음)
    int mode_changed = (flags & (SC_FAST | SC_NONREF)) != d->last_flags;
    d->last_flags = flags & (SC_FAST | SC_NONREF);
    AVRational tb = d->st->time_base;
    int64_t target = d->start + (int64_t)(t / av_q2d(tb) + 0.5);

    int cont = !keyframe_only && !mode_changed && d->last_exact && !d->eof && d->last_pts != AV_NOPTS_VALUE &&
               target > d->last_pts && target - d->last_pts <= av_rescale_q(1500, (AVRational){1, 1000}, tb);
    if (!cont) {
        do_seek(d, target, keyframe_only);
        set_skips(d, flags);
    }
    d->last_exact = !keyframe_only;

    int have = 0;           // frame 에 쓸 만한 프레임이 들어 있는지
    AVFrame *keep = av_frame_alloc();
    int sent_null = 0;
    int r = 0;
    for (int guard = 0; guard < 100000; guard++) {
        r = avcodec_receive_frame(d->cc, d->frame);
        if (r == 0) {
            int64_t p = frame_pts(d->frame);
            av_frame_unref(keep);
            av_frame_move_ref(keep, d->frame);
            have = 1;
            if (keyframe_only || p == AV_NOPTS_VALUE || p + d->frame_dur / 2 >= target) break;
            continue;
        }
        if (r == AVERROR_EOF) { d->eof = 1; break; }
        if (r != AVERROR(EAGAIN)) { set_err(err, errlen, "디코딩 오류", r); break; }
        if (sent_null) { d->eof = 1; break; }
        // 패킷 하나 더 넣기
        r = av_read_frame(d->fmt, d->pkt);
        if (r < 0) {
            avcodec_send_packet(d->cc, NULL);  // 남은 프레임 꺼내기
            sent_null = 1;
            continue;
        }
        if (d->pkt->stream_index != d->si || (keyframe_only && !(d->pkt->flags & AV_PKT_FLAG_KEY))) {
            av_packet_unref(d->pkt);
            continue;
        }
        r = avcodec_send_packet(d->cc, d->pkt);
        av_packet_unref(d->pkt);
        if (keyframe_only && r >= 0) {
            // 키프레임 하나면 충분: 스레드 파이프라인이 더 기다리지 않게 바로 비운다
            avcodec_send_packet(d->cc, NULL);
            sent_null = 1;
        }
    }
    if (keyframe_only) d->eof = 1;  // drain 했으므로 다음엔 seek

    int ret = -1;
    if (have) {
        if (to_rgb(d, keep, out_w, out_h, rgb) == 0) {
            int64_t p = frame_pts(keep);
            d->last_pts = p;
            if (got_t) *got_t = p == AV_NOPTS_VALUE ? t : (p - d->start) * av_q2d(tb);
            ret = 0;
        } else {
            set_err(err, errlen, "색 변환 실패", 0);
        }
    } else if (err && !err[0]) {
        set_err(err, errlen, "프레임 없음", r);
    }
    av_frame_free(&keep);
    return ret;
}

// 키프레임 시각 목록(초). 컨테이너 색인(MP4/MOV/MKV 등)에서 바로 읽으므로 디코딩하지 않는다.
// 색인이 없는 형식(MTS 등)은 0 을 돌려준다.
int sc_keyframes(ScDec *d, double *out, int max) {
    if (!d) return 0;
    int n = avformat_index_get_entries_count(d->st), k = 0;
    double tb = av_q2d(d->st->time_base);
    for (int i = 0; i < n && k < max; i++) {
        const AVIndexEntry *e = avformat_index_get_entry(d->st, i);
        if (e && (e->flags & AVINDEX_KEYFRAME) && e->timestamp != AV_NOPTS_VALUE)
            out[k++] = (e->timestamp - d->start) * tb;
    }
    return k;
}

// ───────────────────────── 오디오 ─────────────────────────
// 재생과 파형용. 원하는 샘플레이트/채널(f32 interleaved)로 변환해서 돌려준다.

#include <libswresample/swresample.h>

typedef struct ScAudio {
    AVFormatContext *fmt;
    AVCodecContext *cc;
    AVStream *st;
    int si;
    AVPacket *pkt;
    AVFrame *frame;
    SwrContext *swr;
    int out_rate, out_ch;
    float *pend;         // 변환됐지만 아직 안 넘긴 샘플
    int pend_frames, pend_pos, pend_cap;
    int64_t skip_frames; // seek 후 목표 시각 전까지 버릴 출력 프레임 수
    double seek_t;
    int need_skip_calc;
    int eof;
} ScAudio;

int sc_audio_channels(ScAudio *a) { return a ? a->out_ch : 0; }

void sc_audio_close(ScAudio *a) {
    if (!a) return;
    swr_free(&a->swr);
    av_frame_free(&a->frame);
    av_packet_free(&a->pkt);
    avcodec_free_context(&a->cc);
    avformat_close_input(&a->fmt);
    av_free(a->pend);
    av_free(a);
}

// 오디오 스트림이 없으면 NULL (err = "오디오 없음")
ScAudio *sc_audio_open(const char *path, int out_rate, int out_ch, double *duration, char *err, int errlen) {
    av_log_set_level(AV_LOG_QUIET);
    ScAudio *a = av_mallocz(sizeof *a);
    if (!a) return NULL;
    a->out_rate = out_rate;
    a->out_ch = out_ch;
    int r = avformat_open_input(&a->fmt, path, NULL, NULL);
    if (r < 0) { set_err(err, errlen, "열 수 없음", r); av_free(a); return NULL; }
    if ((r = avformat_find_stream_info(a->fmt, NULL)) < 0) { set_err(err, errlen, "스트림 정보 없음", r); goto fail; }
    const AVCodec *codec = NULL;
    a->si = av_find_best_stream(a->fmt, AVMEDIA_TYPE_AUDIO, -1, -1, &codec, 0);
    if (a->si < 0 || !codec) { set_err(err, errlen, "오디오 없음", 0); goto fail; }
    a->st = a->fmt->streams[a->si];
    // 영상 등 다른 스트림은 읽지 않음(MP4/MOV 는 그 데이터를 건너뛴다)
    for (unsigned i = 0; i < a->fmt->nb_streams; i++)
        if ((int)i != a->si) a->fmt->streams[i]->discard = AVDISCARD_ALL;
    a->cc = avcodec_alloc_context3(codec);
    avcodec_parameters_to_context(a->cc, a->st->codecpar);
    a->cc->pkt_timebase = a->st->time_base;
    if ((r = avcodec_open2(a->cc, codec, NULL)) < 0) { set_err(err, errlen, "오디오 디코더 열기 실패", r); goto fail; }
    // out_ch <= 0: 원본 채널 수 그대로(파형 피크 검사용 — 업/다운믹스로 레벨이 바뀌지 않게)
    if (out_ch <= 0) {
        out_ch = a->cc->ch_layout.nb_channels > 0 ? a->cc->ch_layout.nb_channels : 2;
        if (out_ch > 8) out_ch = 8;
        a->out_ch = out_ch;
    }
    AVChannelLayout out_layout;
    av_channel_layout_default(&out_layout, out_ch);
    AVChannelLayout in_layout;
    if (a->cc->ch_layout.nb_channels > 0) av_channel_layout_copy(&in_layout, &a->cc->ch_layout);
    else av_channel_layout_default(&in_layout, 2);
    r = swr_alloc_set_opts2(&a->swr, &out_layout, AV_SAMPLE_FMT_FLT, out_rate, &in_layout, a->cc->sample_fmt,
                            a->cc->sample_rate, 0, NULL);
    av_channel_layout_uninit(&in_layout);
    av_channel_layout_uninit(&out_layout);
    if (r < 0 || swr_init(a->swr) < 0) { set_err(err, errlen, "오디오 변환 준비 실패", r); goto fail; }
    a->pkt = av_packet_alloc();
    a->frame = av_frame_alloc();
    if (duration) {
        double d = 0;
        if (a->st->duration != AV_NOPTS_VALUE) d = a->st->duration * av_q2d(a->st->time_base);
        else if (a->fmt->duration != AV_NOPTS_VALUE) d = a->fmt->duration / (double)AV_TIME_BASE;
        *duration = d;
    }
    return a;
fail:
    sc_audio_close(a);
    return NULL;
}

int sc_audio_seek(ScAudio *a, double t) {
    if (!a) return -1;
    int64_t start = a->st->start_time != AV_NOPTS_VALUE ? a->st->start_time : 0;
    int64_t ts = start + (int64_t)(t / av_q2d(a->st->time_base));
    int r = av_seek_frame(a->fmt, a->si, ts, AVSEEK_FLAG_BACKWARD);
    avcodec_flush_buffers(a->cc);
    swr_init(a->swr);  // 내부 지연 버퍼 비우기
    a->pend_frames = a->pend_pos = 0;
    a->eof = 0;
    a->seek_t = t;
    a->need_skip_calc = 1;
    a->skip_frames = 0;
    return r;
}

// 다음 프레임을 디코딩해 pend 에 채움. 0: 채움, 1: 끝, <0: 오류
static int audio_fill(ScAudio *a) {
    for (;;) {
        int r = avcodec_receive_frame(a->cc, a->frame);
        if (r == 0) {
            if (a->need_skip_calc) {
                int64_t p = a->frame->best_effort_timestamp != AV_NOPTS_VALUE ? a->frame->best_effort_timestamp : a->frame->pts;
                int64_t start = a->st->start_time != AV_NOPTS_VALUE ? a->st->start_time : 0;
                if (p != AV_NOPTS_VALUE) {
                    double ft = (p - start) * av_q2d(a->st->time_base);
                    double gap = a->seek_t - ft;
                    a->skip_frames = gap > 0 ? (int64_t)(gap * a->out_rate) : 0;
                }
                a->need_skip_calc = 0;
            }
            int max_out = swr_get_out_samples(a->swr, a->frame->nb_samples);
            if (max_out > a->pend_cap) {
                av_free(a->pend);
                a->pend_cap = max_out + 1024;
                a->pend = av_malloc((size_t)a->pend_cap * a->out_ch * sizeof(float));
                if (!a->pend) return -1;
            }
            uint8_t *out[1] = {(uint8_t *)a->pend};
            int n = swr_convert(a->swr, out, a->pend_cap, (const uint8_t **)a->frame->extended_data, a->frame->nb_samples);
            av_frame_unref(a->frame);
            if (n < 0) return n;
            a->pend_frames = n;
            a->pend_pos = 0;
            if (a->skip_frames > 0) {
                int64_t s = a->skip_frames < n ? a->skip_frames : n;
                a->pend_pos = (int)s;
                a->skip_frames -= s;
            }
            if (a->pend_pos < a->pend_frames) return 0;
            continue;
        }
        if (r == AVERROR_EOF) return 1;
        if (r != AVERROR(EAGAIN)) return r;
        if (a->eof) return 1;
        r = av_read_frame(a->fmt, a->pkt);
        if (r < 0) { avcodec_send_packet(a->cc, NULL); a->eof = 1; continue; }
        if (a->pkt->stream_index == a->si) avcodec_send_packet(a->cc, a->pkt);
        av_packet_unref(a->pkt);
    }
}

// out 에 최대 max_frames 프레임(f32 interleaved) 을 채운다. 반환: 채운 프레임 수, 0 = 끝, <0 = 오류
int sc_audio_read(ScAudio *a, float *out, int max_frames) {
    if (!a) return -1;
    int got = 0;
    while (got < max_frames) {
        if (a->pend_pos >= a->pend_frames) {
            int r = audio_fill(a);
            if (r == 1) break;
            if (r < 0) return got > 0 ? got : r;
        }
        int n = a->pend_frames - a->pend_pos;
        if (n > max_frames - got) n = max_frames - got;
        memcpy(out + (size_t)got * a->out_ch, a->pend + (size_t)a->pend_pos * a->out_ch, (size_t)n * a->out_ch * sizeof(float));
        a->pend_pos += n;
        got += n;
    }
    return got;
}
