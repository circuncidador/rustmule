# syntax=docker/dockerfile:1.7
# Web UI image: builds the Vite app and serves it with nginx, which also
# proxies /api (REST + WebSocket) to the backend.

FROM node:22-alpine AS build
WORKDIR /app
COPY package.json package-lock.json ./
RUN npm ci
COPY . .
RUN npm run build

FROM nginx:1.29-alpine
# The nginx image runs envsubst on /etc/nginx/templates/*.template at start.
ENV RUSTMULE_BACKEND=http://backend:8080
COPY nginx.conf.template /etc/nginx/templates/default.conf.template
COPY --from=build /app/dist /usr/share/nginx/html
EXPOSE 80
