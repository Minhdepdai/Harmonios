#pragma once

#include "harmonios.h"

extern "C" {
uint32_t hm_guest_net_socket_create(const void *context, uint32_t domain,
    uint32_t type, uint32_t protocol, int32_t *descriptor);
uint32_t hm_guest_net_connect(const void *context, int32_t descriptor,
    const HmNetAddress *address);
uint32_t hm_guest_net_send(const void *context, int32_t descriptor,
    const uint8_t *data, size_t size, uint32_t flags,
    const HmNetAddress *destination, size_t *count);
uint32_t hm_guest_net_receive(const void *context, int32_t descriptor,
    uint8_t *output, size_t size, uint32_t flags, HmNetAddress *from,
    size_t *count);
uint32_t hm_guest_net_shutdown(const void *context, int32_t descriptor,
    uint32_t how);
uint32_t hm_guest_net_fcntl(const void *context, int32_t descriptor,
    uint32_t command, uint64_t argument, uint64_t *result);
uint32_t hm_guest_net_socket_error(const void *context, int32_t descriptor,
    int32_t *value);
uint32_t hm_guest_net_poll(const void *context, HmNetPollFd *items,
    size_t count, int32_t timeout, uint32_t *ready_count);
}

unsigned hm_net_socket_call_count();
unsigned hm_net_connect_call_count();
