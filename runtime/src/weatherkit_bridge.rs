//! Live WeatherKit v2 <-> Open-Meteo URL and JSON translation bridge.
//!
//! Replaces the hand-rolled C++ JSON/date parser in
//! `native/platform/execution_probe/kits/network/weatherkit_bridge.h` with
//! `serde_json`-backed Rust.

use serde_json::{json, Value};
use std::ffi::{c_char, CStr, CString};

#[repr(C)]
pub struct WeatherKitParsedUrl {
    pub lat: f64,
    pub lon: f64,
    pub lang: [c_char; 32],
}

pub fn is_availability_url(url: &str) -> bool {
    let host_ok = url.contains("weatherkit.apple.com/")
        || url.contains("weather-data.apple.com/")
        || url.contains("127.0.0.1");
    host_ok && url.contains("/availability/")
}

pub fn parse_weather_url(url: &str) -> Option<(f64, f64, String)> {
    let pos = url.find("/weather/")?;
    let host_ok = url.contains("weatherkit.apple.com")
        || url.contains("weather-data.apple.com")
        || url.contains("weather-edge.apple.com")
        || url.contains("127.0.0.1");
    if !host_ok {
        return None;
    }
    let mut rest = &url[pos + 9..];
    if let Some(q) = rest.find('?') {
        rest = &rest[..q];
    }
    let s1 = rest.find('/')?;
    let after_s1 = &rest[s1 + 1..];
    let s2 = after_s1.find('/')?;
    let lang = &rest[..s1];
    let lat_str = &after_s1[..s2];
    let mut lon_str = &after_s1[s2 + 1..];
    if let Some(s3) = lon_str.find('/') {
        lon_str = &lon_str[..s3];
    }
    let lat: f64 = lat_str.parse().ok()?;
    let lon: f64 = lon_str.parse().ok()?;
    if !lat.is_finite() || !lon.is_finite() {
        return None;
    }
    let lang = if lang.is_empty() {
        "en".to_string()
    } else {
        lang.to_string()
    };
    Some((lat, lon, lang))
}

pub fn build_open_meteo_url(lat: f64, lon: f64) -> String {
    format!(
        "https://api.open-meteo.com/v1/forecast\
         ?latitude={lat:.4}&longitude={lon:.4}\
         &current=temperature_2m,relative_humidity_2m,apparent_temperature,is_day,weather_code,cloud_cover,surface_pressure,wind_speed_10m,wind_direction_10m,wind_gusts_10m\
         &hourly=temperature_2m,apparent_temperature,relative_humidity_2m,precipitation_probability,precipitation,weather_code,cloud_cover,surface_pressure,visibility,wind_speed_10m,wind_direction_10m,uv_index,is_day\
         &daily=weather_code,temperature_2m_max,temperature_2m_min,sunrise,sunset,uv_index_max,precipitation_probability_max,precipitation_sum,wind_speed_10m_max\
         &timezone=GMT&forecast_days=10"
    )
}

pub fn wmo_to_apple_condition(code: i32) -> &'static str {
    match code {
        0 => "Clear",
        1 => "MostlyClear",
        2 => "PartlyCloudy",
        3 => "Cloudy",
        45 | 48 => "Foggy",
        51 | 53 | 55 => "Drizzle",
        56 | 57 => "FreezingDrizzle",
        61 | 63 | 80 | 81 | 82 => "Rain",
        65 => "HeavyRain",
        66 | 67 => "FreezingRain",
        71 | 73 | 77 | 85 | 86 => "Snow",
        75 => "HeavySnow",
        95 | 96 | 99 => "Thunderstorms",
        _ => "PartlyCloudy",
    }
}

pub fn wmo_to_precip_type(code: i32) -> &'static str {
    if (71..=77).contains(&code) || code == 85 || code == 86 {
        "snow"
    } else if matches!(code, 56 | 57 | 66 | 67) {
        "sleet"
    } else if code >= 51 {
        "rain"
    } else {
        "clear"
    }
}

fn format_iso_utc(s: &str) -> String {
    if s.is_empty() {
        "2026-12-11T06:00:00Z".to_string()
    } else if s.len() == 10 {
        format!("{s}T00:00:00Z")
    } else if s.len() == 16 {
        format!("{s}:00Z")
    } else if !s.ends_with('Z') {
        format!("{s}Z")
    } else {
        s.to_string()
    }
}

fn is_leap_year(y: i32) -> bool {
    (y % 4 == 0 && y % 100 != 0) || (y % 400 == 0)
}

fn days_in_month(y: i32, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(y) {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

fn add_days_iso(date_str: &str, days: i32) -> String {
    let mut parts = date_str.split('-');
    let (Some(ys), Some(ms), Some(ds)) = (parts.next(), parts.next(), parts.next()) else {
        return "2026-12-12T00:00:00Z".to_string();
    };
    let (Ok(mut y), Ok(mut m), Ok(mut d)) = (
        ys.parse::<i32>(),
        ms.parse::<u32>(),
        ds.get(..2).unwrap_or(ds).parse::<i32>(),
    ) else {
        return "2026-12-12T00:00:00Z".to_string();
    };
    if !(1..=12).contains(&m) || d < 1 {
        return "2026-12-12T00:00:00Z".to_string();
    }
    d += days;
    while d > days_in_month(y, m) as i32 {
        d -= days_in_month(y, m) as i32;
        m += 1;
        if m > 12 {
            m = 1;
            y += 1;
        }
    }
    while d < 1 {
        m -= 1;
        if m < 1 {
            m = 12;
            y -= 1;
        }
        d += days_in_month(y, m) as i32;
    }
    format!("{y:04}-{m:02}-{d:02}T00:00:00Z")
}

fn num_or(obj: &Value, key: &str, default: f64) -> f64 {
    obj.get(key)
        .and_then(|v| v.as_f64())
        .filter(|v| v.is_finite())
        .unwrap_or(default)
}

fn str_or<'a>(obj: &'a Value, key: &str, default: &'a str) -> &'a str {
    obj.get(key).and_then(|v| v.as_str()).unwrap_or(default)
}

fn num_arr_at(obj: &Value, key: &str, idx: usize, default: f64) -> f64 {
    obj.get(key)
        .and_then(|v| v.as_array())
        .and_then(|a| a.get(idx))
        .and_then(|v| v.as_f64())
        .filter(|v| v.is_finite())
        .unwrap_or(default)
}

fn str_arr(obj: &Value, key: &str) -> Vec<String> {
    obj.get(key)
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

pub fn translate_open_meteo_to_weatherkit_v2(
    src: &str,
    lat: f64,
    lon: f64,
    lang: &str,
) -> Option<String> {
    let root: Value = serde_json::from_str(src).ok()?;
    let cur = root.get("current")?;
    let hourly = root.get("hourly").unwrap_or(&Value::Null);
    let daily = root.get("daily").unwrap_or(&Value::Null);

    let now_iso = format_iso_utc(str_or(cur, "time", "2026-12-11T06:00"));
    let exp_iso = add_days_iso(now_iso.get(..10).unwrap_or("2026-12-11"), 1);
    let temp = num_or(cur, "temperature_2m", 15.0);
    let app_temp = num_or(cur, "apparent_temperature", temp);
    let hum_pct = num_or(cur, "relative_humidity_2m", 50.0);
    let cloud_pct = num_or(cur, "cloud_cover", 25.0);
    let pressure = num_or(cur, "surface_pressure", 1013.25);
    let wind_spd = num_or(cur, "wind_speed_10m", 5.0);
    let wind_dir = num_or(cur, "wind_direction_10m", 180.0).round() as i32;
    let wind_gust = num_or(cur, "wind_gusts_10m", wind_spd);
    let wmo = num_or(cur, "weather_code", 1.0).round() as i32;
    let is_day = num_or(cur, "is_day", 1.0) >= 0.5;
    let dew_pt = temp - ((100.0 - hum_pct) / 5.0);

    let metadata = json!({
        "attributionURL": "https://open-meteo.com",
        "expireTime": exp_iso,
        "language": lang,
        "latitude": (lat * 10000.0).round() / 10000.0,
        "longitude": (lon * 10000.0).round() / 10000.0,
        "providerName": "Open-Meteo",
        "readTime": now_iso,
        "reportedTime": now_iso,
        "temporarilyUnavailable": false,
        "units": "m",
        "version": 1,
    });

    let h_time = str_arr(hourly, "time");
    let hours: Vec<Value> = h_time
        .iter()
        .take(48)
        .enumerate()
        .map(|(i, ts)| {
            let cw = num_arr_at(hourly, "weather_code", i, wmo as f64).round() as i32;
            let ht = num_arr_at(hourly, "temperature_2m", i, temp);
            let hh = num_arr_at(hourly, "relative_humidity_2m", i, hum_pct);
            let precip = num_arr_at(hourly, "precipitation", i, 0.0);
            let pprob = (num_arr_at(hourly, "precipitation_probability", i, 0.0) / 100.0)
                .clamp(0.0, 1.0);
            let ws = num_arr_at(hourly, "wind_speed_10m", i, wind_spd);
            json!({
                "forecastStart": format_iso_utc(ts),
                "cloudCover": (num_arr_at(hourly, "cloud_cover", i, cloud_pct) / 100.0).clamp(0.0, 1.0),
                "conditionCode": wmo_to_apple_condition(cw),
                "daylight": num_arr_at(hourly, "is_day", i, 1.0) >= 0.5,
                "humidity": (hh / 100.0).clamp(0.0, 1.0),
                "precipitationAmount": precip,
                "precipitationIntensity": precip,
                "precipitationChance": pprob,
                "precipitationType": wmo_to_precip_type(cw),
                "pressure": num_arr_at(hourly, "surface_pressure", i, pressure),
                "pressureTrend": "steady",
                "snowfallIntensity": 0.0,
                "snowfallAmount": 0.0,
                "temperature": ht,
                "temperatureApparent": num_arr_at(hourly, "apparent_temperature", i, ht),
                "temperatureDewPoint": ht - ((100.0 - hh) / 5.0),
                "uvIndex": num_arr_at(hourly, "uv_index", i, 1.0).round() as i32,
                "visibility": num_arr_at(hourly, "visibility", i, 16000.0),
                "windDirection": num_arr_at(hourly, "wind_direction_10m", i, wind_dir as f64).round() as i32,
                "windGust": ws * 1.2,
                "windSpeed": ws,
            })
        })
        .collect();

    let d_time = str_arr(daily, "time");
    let d_rise = str_arr(daily, "sunrise");
    let d_set = str_arr(daily, "sunset");
    let days: Vec<Value> = d_time
        .iter()
        .take(10)
        .enumerate()
        .map(|(i, ts)| {
            let dw = num_arr_at(daily, "weather_code", i, wmo as f64).round() as i32;
            let f_start = format_iso_utc(ts);
            let f_end = add_days_iso(ts, 1);
            let rise = d_rise
                .get(i)
                .map(|s| format_iso_utc(s))
                .unwrap_or_else(|| format!("{ts}T23:00:00Z"));
            let sset = d_set
                .get(i)
                .map(|s| format_iso_utc(s))
                .unwrap_or_else(|| format!("{ts}T09:00:00Z"));
            let p_chance =
                (num_arr_at(daily, "precipitation_probability_max", i, 0.0) / 100.0).clamp(0.0, 1.0);
            let p_amt = num_arr_at(daily, "precipitation_sum", i, 0.0);
            let ws = num_arr_at(daily, "wind_speed_10m_max", i, wind_spd);
            let cond = wmo_to_apple_condition(dw);
            let pt = wmo_to_precip_type(dw);
            json!({
                "forecastStart": f_start,
                "forecastEnd": f_end,
                "conditionCode": cond,
                "maxUvIndex": num_arr_at(daily, "uv_index_max", i, 3.0).round() as i32,
                "moonPhase": "waxingCrescent",
                "precipitationAmount": p_amt,
                "precipitationChance": p_chance,
                "precipitationType": pt,
                "snowfallAmount": 0.0,
                "sunrise": rise,
                "sunset": sset,
                "temperatureMax": num_arr_at(daily, "temperature_2m_max", i, temp + 4.0),
                "temperatureMin": num_arr_at(daily, "temperature_2m_min", i, temp - 4.0),
                "daytimeForecast": {
                    "forecastStart": f_start,
                    "forecastEnd": f_end,
                    "cloudCover": 0.3,
                    "conditionCode": cond,
                    "humidity": 0.5,
                    "precipitationAmount": p_amt,
                    "precipitationChance": p_chance,
                    "precipitationType": pt,
                    "snowfallAmount": 0.0,
                    "windDirection": 180,
                    "windSpeed": ws,
                },
                "overnightForecast": {
                    "forecastStart": f_start,
                    "forecastEnd": f_end,
                    "cloudCover": 0.3,
                    "conditionCode": cond,
                    "humidity": 0.6,
                    "precipitationAmount": 0.0,
                    "precipitationChance": p_chance * 0.5,
                    "precipitationType": pt,
                    "snowfallAmount": 0.0,
                    "windDirection": 180,
                    "windSpeed": ws * 0.7,
                },
            })
        })
        .collect();

    let result = json!({
        "currentWeather": {
            "name": "CurrentWeather",
            "metadata": metadata,
            "asOf": now_iso,
            "cloudCover": (cloud_pct / 100.0).clamp(0.0, 1.0),
            "conditionCode": wmo_to_apple_condition(wmo),
            "daylight": is_day,
            "humidity": (hum_pct / 100.0).clamp(0.0, 1.0),
            "precipitationIntensity": 0.0,
            "pressure": pressure,
            "pressureTrend": "steady",
            "temperature": temp,
            "temperatureApparent": app_temp,
            "temperatureDewPoint": dew_pt,
            "uvIndex": 2,
            "visibility": 16000.0,
            "windDirection": wind_dir,
            "windGust": wind_gust,
            "windSpeed": wind_spd,
        },
        "forecastHourly": {
            "name": "HourlyForecast",
            "metadata": metadata,
            "hours": hours,
        },
        "forecastDaily": {
            "name": "DailyForecast",
            "metadata": metadata,
            "days": days,
        },
    });
    serde_json::to_string(&result).ok()
}

/// # Safety
/// `url` must be null or a valid NUL-terminated UTF-8 string.
#[no_mangle]
pub unsafe extern "C" fn hm_rust_wk_is_availability_url(url: *const c_char) -> bool {
    if url.is_null() {
        return false;
    }
    CStr::from_ptr(url).to_str().is_ok_and(is_availability_url)
}

/// # Safety
/// `url` must be a valid NUL-terminated UTF-8 string; `out` must be writable.
#[no_mangle]
pub unsafe extern "C" fn hm_rust_wk_parse_weather_url(
    url: *const c_char,
    out: *mut WeatherKitParsedUrl,
) -> bool {
    if url.is_null() || out.is_null() {
        return false;
    }
    let Ok(url_str) = CStr::from_ptr(url).to_str() else {
        return false;
    };
    let Some((lat, lon, lang)) = parse_weather_url(url_str) else {
        return false;
    };
    let mut lang_buf = [0 as c_char; 32];
    let bytes = lang.as_bytes();
    let copy_len = bytes.len().min(31);
    for i in 0..copy_len {
        lang_buf[i] = bytes[i] as c_char;
    }
    *out = WeatherKitParsedUrl {
        lat,
        lon,
        lang: lang_buf,
    };
    true
}

/// Returns a newly allocated C string that must be freed with `hm_string_free`.
#[no_mangle]
pub extern "C" fn hm_rust_wk_build_open_meteo_url(lat: f64, lon: f64) -> *mut c_char {
    CString::new(build_open_meteo_url(lat, lon))
        .map(CString::into_raw)
        .unwrap_or(std::ptr::null_mut())
}

/// Returns a newly allocated JSON C string to be freed with `hm_string_free`,
/// or null if `src` is not a valid Open-Meteo response.
///
/// # Safety
/// `src` and `lang` must be null or valid NUL-terminated UTF-8 strings.
#[no_mangle]
pub unsafe extern "C" fn hm_rust_wk_translate_open_meteo(
    src: *const c_char,
    lat: f64,
    lon: f64,
    lang: *const c_char,
) -> *mut c_char {
    if src.is_null() {
        return std::ptr::null_mut();
    }
    let Ok(src_str) = CStr::from_ptr(src).to_str() else {
        return std::ptr::null_mut();
    };
    let lang_str = if lang.is_null() {
        "en"
    } else {
        CStr::from_ptr(lang).to_str().unwrap_or("en")
    };
    translate_open_meteo_to_weatherkit_v2(src_str, lat, lon, lang_str)
        .and_then(|s| CString::new(s).ok())
        .map(CString::into_raw)
        .unwrap_or(std::ptr::null_mut())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_urls_and_translates_json() {
        assert!(is_availability_url(
            "https://weatherkit.apple.com/api/v2/availability/CN?dataSets=currentWeather"
        ));
        let (lat, lon, lang) = parse_weather_url(
            "https://weatherkit.apple.com/api/v2/weather/zh-CN/31.2304/121.4737?dataSets=currentWeather",
        )
        .expect("parse ok");
        assert!((lat - 31.2304).abs() < 1e-6);
        assert!((lon - 121.4737).abs() < 1e-6);
        assert_eq!(lang, "zh-CN");

        assert_eq!(add_days_iso("2026-12-31", 1), "2027-01-01T00:00:00Z");
        assert_eq!(wmo_to_apple_condition(95), "Thunderstorms");
        assert_eq!(wmo_to_precip_type(71), "snow");

        let sample = r#"{
            "current":{"time":"2026-12-22T04:00","temperature_2m":12.5,"relative_humidity_2m":60,"weather_code":0,"is_day":1},
            "hourly":{"time":["2026-12-22T04:00"],"temperature_2m":[12.5],"relative_humidity_2m":[60],"weather_code":[0]},
            "daily":{"time":["2026-12-22"],"weather_code":[0],"temperature_2m_max":[16.0],"temperature_2m_min":[8.0]}
        }"#;
        let out = translate_open_meteo_to_weatherkit_v2(sample, 31.2304, 121.4737, "zh-CN")
            .expect("translate ok");
        let parsed: Value = serde_json::from_str(&out).expect("valid json");
        assert_eq!(parsed["currentWeather"]["conditionCode"], "Clear");
        assert_eq!(parsed["forecastHourly"]["hours"].as_array().unwrap().len(), 1);
        assert_eq!(parsed["forecastDaily"]["days"].as_array().unwrap().len(), 1);
    }
}
