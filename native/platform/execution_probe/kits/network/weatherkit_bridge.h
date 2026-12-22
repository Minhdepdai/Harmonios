#pragma once

#include <string>

struct HmRustWeatherKitParsedUrl {
    double lat;
    double lon;
    char lang[32];
};

extern "C" {
bool hm_rust_wk_is_availability_url(const char *url);
bool hm_rust_wk_parse_weather_url(const char *url, HmRustWeatherKitParsedUrl *out);
char *hm_rust_wk_build_open_meteo_url(double lat, double lon);
char *hm_rust_wk_translate_open_meteo(const char *src, double lat, double lon, const char *lang);
void hm_string_free(char *value);
}

namespace hm::probe::kits {

struct WeatherKitRequestMeta {
    double lat = 39.9042;
    double lon = 116.4074;
    std::string lang = "en";
};

inline bool IsWeatherKitAvailabilityUrl(const std::string &url)
{
    return hm_rust_wk_is_availability_url(url.c_str());
}

inline bool ParseWeatherKitWeatherUrl(const std::string &url, WeatherKitRequestMeta &out)
{
    HmRustWeatherKitParsedUrl parsed {};
    if (!hm_rust_wk_parse_weather_url(url.c_str(), &parsed)) return false;
    out.lat = parsed.lat;
    out.lon = parsed.lon;
    out.lang = parsed.lang[0] ? std::string(parsed.lang) : "en";
    return true;
}

inline std::string BuildOpenMeteoUrl(double lat, double lon)
{
    char *raw = hm_rust_wk_build_open_meteo_url(lat, lon);
    if (!raw) return {};
    std::string out(raw);
    hm_string_free(raw);
    return out;
}

inline std::string TranslateOpenMeteoToWeatherKitV2(
    const std::string &src,
    const WeatherKitRequestMeta &meta)
{
    char *raw = hm_rust_wk_translate_open_meteo(
        src.c_str(), meta.lat, meta.lon, meta.lang.c_str());
    if (!raw) return {};
    std::string out(raw);
    hm_string_free(raw);
    return out;
}

} // namespace hm::probe::kits
