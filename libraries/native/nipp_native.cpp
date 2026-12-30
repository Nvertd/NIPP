// The small C interface NIPP uses to reach LibRaw and libwebp.
//
// LibRaw's longest loops (demosaicing, white balance, color matrix) are split
// into bands here and handed to `run`, which NIPP gives. It runs them on
// several threads. The arithmetic is LibRaw's own.

#include "internal/libraw_cxx_defs.h"
#include "webp/encode.h"

#include <cstring>

extern "C" {

typedef void (*nipp_body)(void *data, int index);
// Calls body(data, i) for each i below count, in any order, and returns when all are done.
typedef void (*nipp_run)(void *context, int count, nipp_body body, void *data);

struct NippInfo {
  int32_t width, height; // visible size, not turned
  int32_t flip;
  int32_t left, top;
  int32_t pitch, raw_height; // in pixels
  uint32_t filters;
  int32_t colors;
  int32_t plain; // 1 when the simple quick conversion is right for this file
  int32_t fixed_maximum;
  uint32_t maximum;
  uint32_t black[4]; // for each position in a 2 x 2 cell
  float maximum_threshold;
  float camera_balance[4]; // as the camera noted it
  float daylight_balance[4];
  float matrix[3][4]; // camera to sRGB
  const uint16_t *raw;
};
}

class Photo : public LibRaw {
public:
  nipp_run run = nullptr;
  void *context = nullptr;
  volatile bool out_of_memory = false;

  using LibRaw::callbacks;

  Photo() : LibRaw(LIBRAW_OPTIONS_NONE) {}

  void each(int count, nipp_body body, void *data) {
    if (run)
      run(context, count, body, data);
    else
      for (int i = 0; i < count; i++)
        body(data, i);
  }

  int color_at(int row, int col) const {
    return imgdata.idata.filters >> (((row << 1 & 14) | (col & 1)) << 1) & 3;
  }

  void info(NippInfo &out) {
    const auto &sizes = imgdata.sizes;
    const auto &color = imgdata.color;
    memset(&out, 0, sizeof out);
    out.width = sizes.width;
    out.height = sizes.height;
    out.flip = sizes.flip;
    out.left = sizes.left_margin;
    out.top = sizes.top_margin;
    out.pitch = sizes.raw_pitch / 2;
    out.raw_height = sizes.raw_height;
    out.filters = imgdata.idata.filters;
    out.colors = imgdata.idata.colors;
    libraw_decoder_info_t decoder;
    get_decoder_info(&decoder);
    out.fixed_maximum = !!(decoder.decoder_flags & LIBRAW_DECODER_FIXEDMAXC);
    out.maximum = color.maximum;
    out.maximum_threshold = imgdata.params.adjust_maximum_thr;
    out.raw = imgdata.rawdata.raw_image;
    bool measured_white = false;
    for (auto &row : color.white)
      for (auto value : row)
        measured_white |= value != 0;
    // LibRaw repairs zeros in Panasonic files, and turns some Fuji sensors
    out.plain = imgdata.idata.maker_index != LIBRAW_CAMERAMAKER_Panasonic &&
                !imgdata.rawdata.ioparams.fuji_width && fabs(sizes.pixel_aspect - 1.0) < 0.005 && !measured_white &&
                color.cblack[4] <= 2 && color.cblack[5] <= 2 && out.filters >= 1000 && out.colors == 3 && out.raw;
    for (int i = 0; i < 4; i++) {
      unsigned pattern = 0;
      if (color.cblack[4] && color.cblack[5])
        pattern = color.cblack[6 + (i / 2 % color.cblack[4]) * color.cblack[5] + i % 2 % color.cblack[5]];
      out.black[i] = color.black + color.cblack[out.filters ? color_at(i / 2, i % 2) : i] + pattern;
      out.camera_balance[i] = color.cam_mul[i];
      out.daylight_balance[i] = color.pre_mul[i];
      for (int row = 0; row < 3; row++)
        out.matrix[row][i] = color.rgb_cam[row][i];
    }
  }

  // The camera's own frame, without the dark edge around it. An odd shift would
  // move the colors of the sensor's pattern.
  void crop() {
    const auto &sizes = imgdata.sizes;
    const auto &inner = sizes.raw_inset_crops[0];
    bool even = (inner.cleft - sizes.left_margin) % 2 == 0 && (inner.ctop - sizes.top_margin) % 2 == 0;
    if (imgdata.idata.filters >= 1000 && even)
      adjust_to_raw_inset_crop(1, 0.8f);
  }

  static void interpolate(void *self) {
    Photo &photo = *static_cast<Photo *>(static_cast<LibRaw *>(self));
    photo.cielab(0, 0);
    photo.border_interpolate(5);
    int rows = photo.imgdata.sizes.height - 7;
    if (rows > 0)
      photo.each((rows + LIBRAW_AHD_TILE - 7) / (LIBRAW_AHD_TILE - 6), interpolate_band, &photo);
  }

  static void interpolate_band(void *self, int index) {
    Photo &photo = *static_cast<Photo *>(self);
    const int tile = LIBRAW_AHD_TILE;
    typedef ushort(*Colors)[LIBRAW_AHD_TILE][LIBRAW_AHD_TILE][3];
    typedef short(*Lab)[LIBRAW_AHD_TILE][LIBRAW_AHD_TILE][3];
    typedef char(*Even)[LIBRAW_AHD_TILE][2];
    char *room = static_cast<char *>(::calloc(26 * size_t(tile) * tile, 1));
    if (!room) {
      photo.out_of_memory = true;
      return;
    }
    Colors rgb = reinterpret_cast<Colors>(room);
    Lab lab = reinterpret_cast<Lab>(room + 12 * tile * tile);
    Even even = reinterpret_cast<Even>(room + 24 * tile * tile);
    int top = 2 + index * (tile - 6);
    for (int left = 2; left < photo.imgdata.sizes.width - 5; left += tile - 6) {
      photo.ahd_interpolate_green_h_and_v(top, left, rgb);
      photo.ahd_interpolate_r_and_b_and_convert_to_cielab(top, left, rgb, lab);
      photo.ahd_interpolate_build_homogeneity_map(top, left, lab, even);
      photo.ahd_interpolate_combine_homogeneous_pixels(top, left, rgb, even);
    }
    ::free(room);
  }

  struct Scale {
    Photo *photo;
    float *factors;
  };

  void scale_colors_loop(float factors[4]) override {
    // a black level that repeats in a pattern is rare, LibRaw does it
    if (imgdata.color.cblack[4] && imgdata.color.cblack[5])
      return LibRaw::scale_colors_loop(factors);
    Scale job = {this, factors};
    each((imgdata.sizes.iheight + 63) / 64, scale_band, &job);
  }

  static void scale_band(void *data, int index) {
    Scale &job = *static_cast<Scale *>(data);
    auto &photo = job.photo->imgdata;
    size_t width = photo.sizes.iwidth, end = MIN(size_t(index + 1) * 64, size_t(photo.sizes.iheight)) * width;
    const unsigned *black = photo.color.cblack;
    bool any = black[0] || black[1] || black[2] || black[3];
    for (size_t i = size_t(index) * 64 * width; i < end; i++)
      for (int c = 0; c < 4; c++) {
        int value = photo.image[i][c];
        if (any && !value)
          continue;
        value = int((value - int(black[c])) * job.factors[c]);
        photo.image[i][c] = CLIP(value);
      }
  }

  struct Matrix {
    Photo *photo;
    float (*rows)[4];
  };

  void convert_to_rgb_loop(float rows[3][4]) override {
    if (imgdata.idata.colors != 3 || libraw_internal_data.internal_output_params.raw_color)
      return LibRaw::convert_to_rgb_loop(rows);
    Matrix job = {this, rows};
    each((imgdata.sizes.height + 63) / 64, matrix_band, &job);
  }

  static void matrix_band(void *data, int index) {
    Matrix &job = *static_cast<Matrix *>(data);
    auto &photo = job.photo->imgdata;
    size_t width = photo.sizes.width, end = MIN(size_t(index + 1) * 64, size_t(photo.sizes.height)) * width;
    for (size_t i = size_t(index) * 64 * width; i < end; i++) {
      ushort *pixel = photo.image[i];
      float out[3];
      for (int c = 0; c < 3; c++)
        out[c] = job.rows[c][0] * pixel[0] + job.rows[c][1] * pixel[1] + job.rows[c][2] * pixel[2];
      for (int c = 0; c < 3; c++)
        pixel[c] = CLIP((int)out[c]);
    }
  }
};

extern "C" {

// Opens the bytes of a RAW file, which have to stay until nipp_raw_close.
void *nipp_raw_open(const uint8_t *bytes, size_t length, int32_t *error) {
  Photo *photo = nullptr;
  try {
    photo = new Photo;
    *error = photo->open_buffer(bytes, length);
    if (*error == LIBRAW_SUCCESS)
      *error = photo->unpack();
    if (*error == LIBRAW_SUCCESS) {
      photo->crop();
      return photo;
    }
  } catch (...) {
    *error = LIBRAW_UNSUFFICIENT_MEMORY;
  }
  delete photo;
  return nullptr;
}

void nipp_raw_close(void *photo) { delete static_cast<Photo *>(photo); }

const char *nipp_raw_error(int32_t code) { return LibRaw::strerror(code); }

void nipp_raw_info(void *photo, NippInfo *out) { static_cast<Photo *>(photo)->info(*out); }

// balance: 0 the camera's, 1 LibRaw's automatic one, 2 the four factors given.
// space: LibRaw's number of the output color space.
// The result has four 16-bit values a pixel, linear, not turned upright, and
// stays until nipp_raw_close.
int32_t nipp_raw_develop(void *handle, int32_t balance, const float *factors, int32_t space, int32_t half,
                         nipp_run run, void *context, const uint16_t **pixels, int32_t *width, int32_t *height) {
  Photo &photo = *static_cast<Photo *>(handle);
  photo.run = run;
  photo.context = context;
  auto &params = photo.imgdata.params;
  params.output_bps = 16;
  params.no_auto_bright = 1;
  params.user_qual = 3; // AHD
  params.half_size = half;
  params.use_camera_wb = balance == 0;
  params.use_auto_wb = balance == 1;
  params.output_color = space;
  for (int i = 0; i < 4; i++)
    params.user_mul[i] = balance == 2 ? factors[i] : 0;
  const auto &id = photo.imgdata.idata;
  bool bayer = id.filters > 1000 && id.colors == 3;
  for (int row = 0; bayer && row < 4; row++)
    for (int col = 0; col < 8; col++)
      bayer &= photo.color_at(row, col) != photo.color_at(row + 1, col) &&
               photo.color_at(row, col) != photo.color_at(row, col + 1);
  photo.callbacks.interpolate_bayer_cb = bayer && !half ? Photo::interpolate : nullptr;
  try {
    int code = photo.dcraw_process();
    if (code != LIBRAW_SUCCESS)
      return code;
  } catch (...) {
    return LIBRAW_UNSUFFICIENT_MEMORY;
  }
  if (photo.out_of_memory)
    return LIBRAW_UNSUFFICIENT_MEMORY;
  if (id.colors != 3)
    return LIBRAW_FILE_UNSUPPORTED;
  *pixels = photo.imgdata.image[0];
  *width = photo.imgdata.sizes.width;
  *height = photo.imgdata.sizes.height;
  return LIBRAW_SUCCESS;
}

// 8-bit RGB to WebP. lossless: 0 to 9 for how hard it tries, or -1 for lossy at
// `quality`. The result is freed with nipp_webp_free. Null when it failed, with
// libwebp's reason in `error`.
uint8_t *nipp_webp(const uint8_t *rgb, int32_t width, int32_t height, float quality, int32_t lossless,
                   size_t *length, int32_t *error) {
  WebPConfig config;
  WebPPicture picture;
  *error = 0;
  if (!WebPConfigInit(&config) || !WebPPictureInit(&picture))
    return nullptr;
  if (lossless >= 0) {
    WebPConfigLosslessPreset(&config, lossless);
  } else {
    config.quality = quality;
    config.method = 4;
    config.use_sharp_yuv = 1;
  }
  picture.use_argb = 1;
  picture.width = width;
  picture.height = height;
  WebPMemoryWriter writer;
  WebPMemoryWriterInit(&writer);
  picture.writer = WebPMemoryWrite;
  picture.custom_ptr = &writer;
  bool good = WebPPictureImportRGB(&picture, rgb, width * 3) && WebPEncode(&config, &picture);
  *error = picture.error_code;
  WebPPictureFree(&picture);
  if (!good) {
    WebPMemoryWriterClear(&writer);
    return nullptr;
  }
  *length = writer.size;
  return writer.mem;
}

void nipp_webp_free(uint8_t *data) { WebPFree(data); }
}
