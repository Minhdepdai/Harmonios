#pragma once

#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <ctime>
#include <string>
#include <vector>

namespace hm::probe::kits {

struct WeatherKitRequestMeta {
    double lat = 39.9042;
    double lon = 116.4074;
    std::string lang = "en";
};

inline bool IsWeatherKitAvailabilityUrl(const std::string &url)
{
    return (url.find("weatherkit.apple.com/") != std::string::npos ||
            url.find("weather-data.apple.com/") != std::string::npos ||
            url.find("127.0.0.1") != std::string::npos) &&
           url.find("/availability/") != std::string::npos;
}

inline bool ParseWeatherKitWeatherUrl(const std::string &url, WeatherKitRequestMeta &out)
{
    const size_t pos = url.find("/weather/");
    if (pos == std::string::npos) return false;
    if (url.find("weatherkit.apple.com") == std::string::npos &&
        url.find("weather-data.apple.com") == std::string::npos &&
        url.find("weather-edge.apple.com") == std::string::npos &&
        url.find("127.0.0.1") == std::string::npos) {
        return false;
    }
    // Format: .../api/v2/weather/{lang}/{lat}/{lon}?...
    std::string rest = url.substr(pos + 9);
    const size_t q = rest.find('?');
    if (q != std::string::npos) rest.resize(q);
    const size_t s1 = rest.find('/');
    if (s1 == std::string::npos) return false;
    const size_t s2 = rest.find('/', s1 + 1);
    if (s2 == std::string::npos) return false;
    std::string lang = rest.substr(0, s1);
    std::string latStr = rest.substr(s1 + 1, s2 - s1 - 1);
    std::string lonStr = rest.substr(s2 + 1);
    const size_t s3 = lonStr.find('/');
    if (s3 != std::string::npos) lonStr.resize(s3);
    char *e1 = nullptr;
    char *e2 = nullptr;
    const double lat = std::strtod(latStr.c_str(), &e1);
    const double lon = std::strtod(lonStr.c_str(), &e2);
    if (e1 == latStr.c_str() || e2 == lonStr.c_str()) return false;
    if (!std::isfinite(lat) || !std::isfinite(lon)) return false;
    out.lat = lat;
    out.lon = lon;
    out.lang = lang.empty() ? "en" : lang;
    return true;
}

inline std::string BuildOpenMeteoUrl(double lat, double lon)
{
    char buf[768];
    std::snprintf(
        buf, sizeof(buf),
        "https://api.open-meteo.com/v1/forecast"
        "?latitude=%.4f&longitude=%.4f"
        "&current=temperature_2m,relative_humidity_2m,apparent_temperature,is_day,weather_code,cloud_cover,surface_pressure,wind_speed_10m,wind_direction_10m,wind_gusts_10m"
        "&hourly=temperature_2m,apparent_temperature,relative_humidity_2m,precipitation_probability,precipitation,weather_code,cloud_cover,surface_pressure,visibility,wind_speed_10m,wind_direction_10m,uv_index,is_day"
        "&daily=weather_code,temperature_2m_max,temperature_2m_min,sunrise,sunset,uv_index_max,precipitation_probability_max,precipitation_sum,wind_speed_10m_max"
        "&timezone=GMT&forecast_days=10",
        lat, lon);
    return std::string(buf);
}

inline const char *WmoToAppleCondition(int code)
{
    switch (code) {
        case 0: return "Clear";
        case 1: return "MostlyClear";
        case 2: return "PartlyCloudy";
        case 3: return "Cloudy";
        case 45: case 48: return "Foggy";
        case 51: case 53: case 55: return "Drizzle";
        case 56: case 57: return "FreezingDrizzle";
        case 61: case 63: return "Rain";
        case 65: return "HeavyRain";
        case 66: case 67: return "FreezingRain";
        case 71: case 73: case 77: return "Snow";
        case 75: return "HeavySnow";
        case 80: case 81: case 82: return "Rain";
        case 85: case 86: return "Snow";
        case 95: case 96: case 99: return "Thunderstorms";
        default: return "PartlyCloudy";
    }
}

inline const char *WmoToPrecipType(int code)
{
    if (code >= 71 && code <= 77) return "snow";
    if (code == 85 || code == 86) return "snow";
    if (code == 56 || code == 57 || code == 66 || code == 67) return "sleet";
    if (code >= 51) return "rain";
    return "clear";
}

inline std::string FormatIsoUtc(std::string s)
{
    if (s.empty()) return "2026-12-11T06:00:00Z";
    if (s.size() == 10) return s + "T00:00:00Z";
    if (s.size() == 16) return s + ":00Z";
    if (s.back() != 'Z') return s + "Z";
    return s;
}

inline std::string AddDaysIso(const std::string &dateStr, int days)
{
    int y = 2026, m = 12, d = 11;
    if (std::sscanf(dateStr.c_str(), "%d-%d-%d", &y, &m, &d) == 3) {
        std::tm t {};
        t.tm_year = y - 1900;
        t.tm_mon = m - 1;
        t.tm_mday = d + days;
        std::mktime(&t);
        char buf[32];
        std::snprintf(buf, sizeof(buf), "%04d-%02d-%02dT00:00:00Z",
            t.tm_year + 1900, t.tm_mon + 1, t.tm_mday);
        return std::string(buf);
    }
    return "2026-12-12T00:00:00Z";
}

inline std::string ExtractJsonObject(const std::string &src, const std::string &key)
{
    const std::string needle = "\"" + key + "\":{";
    const size_t start = src.find(needle);
    if (start == std::string::npos) return {};
    size_t i = start + needle.size() - 1;
    int depth = 0;
    bool inStr = false;
    for (size_t p = i; p < src.size(); ++p) {
        const char c = src[p];
        if (c == '"' && (p == 0 || src[p - 1] != '\\')) inStr = !inStr;
        if (inStr) continue;
        if (c == '{') ++depth;
        else if (c == '}') {
            if (--depth == 0) return src.substr(i, p - i + 1);
        }
    }
    return {};
}

inline double ReadJsonNum(const std::string &obj, const std::string &key, double defVal)
{
    const std::string needle = "\"" + key + "\":";
    const size_t pos = obj.find(needle);
    if (pos == std::string::npos) return defVal;
    const char *p = obj.c_str() + pos + needle.size();
    while (*p == ' ' || *p == '\t') ++p;
    char *end = nullptr;
    const double v = std::strtod(p, &end);
    return (end != p && std::isfinite(v)) ? v : defVal;
}

inline std::string ReadJsonStr(const std::string &obj, const std::string &key, const std::string &defVal)
{
    const std::string needle = "\"" + key + "\":\"";
    const size_t pos = obj.find(needle);
    if (pos == std::string::npos) return defVal;
    const size_t s = pos + needle.size();
    const size_t e = obj.find('"', s);
    if (e == std::string::npos) return defVal;
    return obj.substr(s, e - s);
}

inline std::vector<double> ReadJsonNumArray(const std::string &obj, const std::string &key)
{
    std::vector<double> out;
    const std::string needle = "\"" + key + "\":[";
    const size_t pos = obj.find(needle);
    if (pos == std::string::npos) return out;
    const size_t endBracket = obj.find(']', pos + needle.size());
    if (endBracket == std::string::npos) return out;
    const char *p = obj.c_str() + pos + needle.size();
    const char *lim = obj.c_str() + endBracket;
    while (p < lim) {
        while (p < lim && (*p == ' ' || *p == ',' || *p == '\t')) ++p;
        if (p >= lim) break;
        if (*p == 'n') { // null
            out.push_back(0.0);
            while (p < lim && *p != ',') ++p;
            continue;
        }
        char *e = nullptr;
        const double v = std::strtod(p, &e);
        if (e == p) break;
        out.push_back(std::isfinite(v) ? v : 0.0);
        p = e;
    }
    return out;
}

inline std::vector<std::string> ReadJsonStrArray(const std::string &obj, const std::string &key)
{
    std::vector<std::string> out;
    const std::string needle = "\"" + key + "\":[";
    const size_t pos = obj.find(needle);
    if (pos == std::string::npos) return out;
    const size_t endBracket = obj.find(']', pos + needle.size());
    if (endBracket == std::string::npos) return out;
    size_t p = pos + needle.size();
    while (p < endBracket) {
        const size_t q1 = obj.find('"', p);
        if (q1 == std::string::npos || q1 >= endBracket) break;
        const size_t q2 = obj.find('"', q1 + 1);
        if (q2 == std::string::npos || q2 >= endBracket) break;
        out.push_back(obj.substr(q1 + 1, q2 - q1 - 1));
        p = q2 + 1;
    }
    return out;
}

inline std::string TranslateOpenMeteoToWeatherKitV2(
    const std::string &src,
    const WeatherKitRequestMeta &meta)
{
    const std::string cur = ExtractJsonObject(src, "current");
    const std::string hourly = ExtractJsonObject(src, "hourly");
    const std::string daily = ExtractJsonObject(src, "daily");
    if (cur.empty()) return {};

    const std::string nowIso = FormatIsoUtc(ReadJsonStr(cur, "time", "2026-12-11T06:00"));
    const std::string expIso = AddDaysIso(nowIso.substr(0, 10), 1);
    const double temp = ReadJsonNum(cur, "temperature_2m", 15.0);
    const double appTemp = ReadJsonNum(cur, "apparent_temperature", temp);
    const double humPct = ReadJsonNum(cur, "relative_humidity_2m", 50.0);
    const double cloudPct = ReadJsonNum(cur, "cloud_cover", 25.0);
    const double pressure = ReadJsonNum(cur, "surface_pressure", 1013.25);
    const double windSpd = ReadJsonNum(cur, "wind_speed_10m", 5.0);
    const int windDir = static_cast<int>(std::lround(ReadJsonNum(cur, "wind_direction_10m", 180.0)));
    const double windGust = ReadJsonNum(cur, "wind_gusts_10m", windSpd);
    const int wmo = static_cast<int>(std::lround(ReadJsonNum(cur, "weather_code", 1.0)));
    const bool isDay = ReadJsonNum(cur, "is_day", 1.0) >= 0.5;
    const double dewPt = temp - ((100.0 - humPct) / 5.0);

    char metaJson[384];
    std::snprintf(
        metaJson, sizeof(metaJson),
        "{\"attributionURL\":\"https://open-meteo.com\",\"expireTime\":\"%s\","
        "\"language\":\"%s\",\"latitude\":%.4f,\"longitude\":%.4f,"
        "\"providerName\":\"Open-Meteo\",\"readTime\":\"%s\","
        "\"reportedTime\":\"%s\",\"temporarilyUnavailable\":false,\"units\":\"m\",\"version\":1}",
        expIso.c_str(), meta.lang.c_str(), meta.lat, meta.lon, nowIso.c_str(), nowIso.c_str());

    std::string out;
    out.reserve(16384);
    char buf[1024];
    std::snprintf(
        buf, sizeof(buf),
        "{\"currentWeather\":{\"name\":\"CurrentWeather\",\"metadata\":%s,"
        "\"asOf\":\"%s\",\"cloudCover\":%.2f,\"conditionCode\":\"%s\","
        "\"daylight\":%s,\"humidity\":%.2f,\"precipitationIntensity\":0.0,"
        "\"pressure\":%.1f,\"pressureTrend\":\"steady\","
        "\"temperature\":%.1f,\"temperatureApparent\":%.1f,\"temperatureDewPoint\":%.1f,"
        "\"uvIndex\":2,\"visibility\":16000.0,"
        "\"windDirection\":%d,\"windGust\":%.1f,\"windSpeed\":%.1f}",
        metaJson, nowIso.c_str(), std::min(1.0, std::max(0.0, cloudPct / 100.0)),
        WmoToAppleCondition(wmo), isDay ? "true" : "false",
        std::min(1.0, std::max(0.0, humPct / 100.0)),
        pressure, temp, appTemp, dewPt, windDir, windGust, windSpd);
    out += buf;

    // Hourly forecast (up to 48 hours)
    const auto hTime = ReadJsonStrArray(hourly, "time");
    const auto hTemp = ReadJsonNumArray(hourly, "temperature_2m");
    const auto hApp = ReadJsonNumArray(hourly, "apparent_temperature");
    const auto hHum = ReadJsonNumArray(hourly, "relative_humidity_2m");
    const auto hPProb = ReadJsonNumArray(hourly, "precipitation_probability");
    const auto hPrecip = ReadJsonNumArray(hourly, "precipitation");
    const auto hWmo = ReadJsonNumArray(hourly, "weather_code");
    const auto hCloud = ReadJsonNumArray(hourly, "cloud_cover");
    const auto hPres = ReadJsonNumArray(hourly, "surface_pressure");
    const auto hVis = ReadJsonNumArray(hourly, "visibility");
    const auto hWSpd = ReadJsonNumArray(hourly, "wind_speed_10m");
    const auto hWDir = ReadJsonNumArray(hourly, "wind_direction_10m");
    const auto hUv = ReadJsonNumArray(hourly, "uv_index");
    const auto hDay = ReadJsonNumArray(hourly, "is_day");

    auto at = [](const std::vector<double> &v, size_t i, double d) {
        return i < v.size() ? v[i] : d;
    };

    out += ",\"forecastHourly\":{\"name\":\"HourlyForecast\",\"metadata\":";
    out += metaJson;
    out += ",\"hours\":[";
    const size_t hCount = std::min<size_t>(hTime.size(), 48);
    for (size_t i = 0; i < hCount; ++i) {
        if (i > 0) out.push_back(',');
        const int cw = static_cast<int>(std::lround(at(hWmo, i, wmo)));
        const double ht = at(hTemp, i, temp);
        const double hh = at(hHum, i, humPct);
        std::snprintf(
            buf, sizeof(buf),
            "{\"forecastStart\":\"%s\",\"cloudCover\":%.2f,\"conditionCode\":\"%s\","
            "\"daylight\":%s,\"humidity\":%.2f,\"precipitationAmount\":%.2f,"
            "\"precipitationIntensity\":%.2f,\"precipitationChance\":%.2f,"
            "\"precipitationType\":\"%s\",\"pressure\":%.1f,\"pressureTrend\":\"steady\","
            "\"snowfallIntensity\":0.0,\"snowfallAmount\":0.0,"
            "\"temperature\":%.1f,\"temperatureApparent\":%.1f,\"temperatureDewPoint\":%.1f,"
            "\"uvIndex\":%d,\"visibility\":%.1f,\"windDirection\":%d,\"windGust\":%.1f,\"windSpeed\":%.1f}",
            FormatIsoUtc(hTime[i]).c_str(),
            std::min(1.0, std::max(0.0, at(hCloud, i, cloudPct) / 100.0)),
            WmoToAppleCondition(cw),
            at(hDay, i, 1.0) >= 0.5 ? "true" : "false",
            std::min(1.0, std::max(0.0, hh / 100.0)),
            at(hPrecip, i, 0.0), at(hPrecip, i, 0.0),
            std::min(1.0, std::max(0.0, at(hPProb, i, 0.0) / 100.0)),
            WmoToPrecipType(cw),
            at(hPres, i, pressure),
            ht, at(hApp, i, ht), ht - ((100.0 - hh) / 5.0),
            static_cast<int>(std::lround(at(hUv, i, 1.0))),
            at(hVis, i, 16000.0),
            static_cast<int>(std::lround(at(hWDir, i, windDir))),
            at(hWSpd, i, windSpd) * 1.2, at(hWSpd, i, windSpd));
        out += buf;
    }
    out += "]}";

    // Daily forecast (10 days)
    const auto dTime = ReadJsonStrArray(daily, "time");
    const auto dWmo = ReadJsonNumArray(daily, "weather_code");
    const auto dMax = ReadJsonNumArray(daily, "temperature_2m_max");
    const auto dMin = ReadJsonNumArray(daily, "temperature_2m_min");
    const auto dRise = ReadJsonStrArray(daily, "sunrise");
    const auto dSet = ReadJsonStrArray(daily, "sunset");
    const auto dUv = ReadJsonNumArray(daily, "uv_index_max");
    const auto dPProb = ReadJsonNumArray(daily, "precipitation_probability_max");
    const auto dPSum = ReadJsonNumArray(daily, "precipitation_sum");
    const auto dWSpd = ReadJsonNumArray(daily, "wind_speed_10m_max");

    out += ",\"forecastDaily\":{\"name\":\"DailyForecast\",\"metadata\":";
    out += metaJson;
    out += ",\"days\":[";
    const size_t dCount = std::min<size_t>(dTime.size(), 10);
    for (size_t i = 0; i < dCount; ++i) {
        if (i > 0) out.push_back(',');
        const int dw = static_cast<int>(std::lround(at(dWmo, i, wmo)));
        const std::string fStart = FormatIsoUtc(dTime[i]);
        const std::string fEnd = AddDaysIso(dTime[i], 1);
        const std::string rise = (i < dRise.size()) ? FormatIsoUtc(dRise[i]) : (dTime[i] + "T23:00:00Z");
        const std::string sset = (i < dSet.size()) ? FormatIsoUtc(dSet[i]) : (dTime[i] + "T09:00:00Z");
        const double pChance = std::min(1.0, std::max(0.0, at(dPProb, i, 0.0) / 100.0));
        const double pAmt = at(dPSum, i, 0.0);
        const double ws = at(dWSpd, i, windSpd);
        const char *cond = WmoToAppleCondition(dw);
        const char *pt = WmoToPrecipType(dw);
        std::snprintf(
            buf, sizeof(buf),
            "{\"forecastStart\":\"%s\",\"forecastEnd\":\"%s\",\"conditionCode\":\"%s\","
            "\"maxUvIndex\":%d,\"moonPhase\":\"waxingCrescent\","
            "\"precipitationAmount\":%.2f,\"precipitationChance\":%.2f,\"precipitationType\":\"%s\","
            "\"snowfallAmount\":0.0,\"sunrise\":\"%s\",\"sunset\":\"%s\","
            "\"temperatureMax\":%.1f,\"temperatureMin\":%.1f,"
            "\"daytimeForecast\":{\"forecastStart\":\"%s\",\"forecastEnd\":\"%s\","
            "\"cloudCover\":0.3,\"conditionCode\":\"%s\",\"humidity\":0.5,"
            "\"precipitationAmount\":%.2f,\"precipitationChance\":%.2f,\"precipitationType\":\"%s\","
            "\"snowfallAmount\":0.0,\"windDirection\":180,\"windSpeed\":%.1f},"
            "\"overnightForecast\":{\"forecastStart\":\"%s\",\"forecastEnd\":\"%s\","
            "\"cloudCover\":0.3,\"conditionCode\":\"%s\",\"humidity\":0.6,"
            "\"precipitationAmount\":0.0,\"precipitationChance\":%.2f,\"precipitationType\":\"%s\","
            "\"snowfallAmount\":0.0,\"windDirection\":180,\"windSpeed\":%.1f}}",
            fStart.c_str(), fEnd.c_str(), cond,
            static_cast<int>(std::lround(at(dUv, i, 3.0))),
            pAmt, pChance, pt, rise.c_str(), sset.c_str(),
            at(dMax, i, temp + 4.0), at(dMin, i, temp - 4.0),
            fStart.c_str(), fEnd.c_str(), cond, pAmt, pChance, pt, ws,
            fStart.c_str(), fEnd.c_str(), cond, pChance * 0.5, pt, ws * 0.7);
        out += buf;
    }
    out += "]}}";
    return out;
}

} // namespace hm::probe::kits
